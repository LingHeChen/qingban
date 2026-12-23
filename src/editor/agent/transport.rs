//! One local socket per desktop, one persistent connection per stdio client.
//! No TCP listener, file payloads or grant tokens in the discovery directory.
use super::*;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    sync::{
        Mutex,
        atomic::AtomicU64,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};
const MAX_LINE: usize = 2 * 1024 * 1024;
const MAX_PENDING: usize = 12;
const CLOSED: &str = "轻办连接已关闭，请重新列出工作簿并申请授权";

fn name(key: &str) -> io::Result<Name<'static>> {
    #[cfg(windows)]
    return format!("qingban-gpui-mcp-{key}")
        .to_ns_name::<interprocess::local_socket::GenericNamespaced>();
    #[cfg(unix)]
    return format!("/tmp/qingban-gpui-{key}.sock")
        .to_fs_name::<interprocess::local_socket::GenericFilePath>();
}

pub(super) fn line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut data = vec![];
    let len = reader
        .take((MAX_LINE + 1) as u64)
        .read_until(b'\n', &mut data)?;
    if len > MAX_LINE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MCP 消息超过 2 MiB",
        ));
    }
    Ok((len != 0).then_some(data))
}
fn write(writer: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()
}
#[derive(Serialize, Deserialize)]
enum Packet {
    Request(u64, String, Call),
    // A chart can be sent to a presentation opened in a different desktop
    // instance. These frames are private to the bridge, never MCP tool args.
    FetchChart(u64, String),
    CheckChart(u64, String),
    TransferChart(u64, String, Call, Box<charts::Data>),
    Cancel(u64),
    Bye,
}
struct Writer(Arc<Stream>, Mutex<()>);
impl Writer {
    fn send(&self, msg: &impl Serialize) -> io::Result<()> {
        let _hold = self.1.lock().unwrap();
        write(&mut &*self.0, msg)
    }
}

pub(super) struct Session {
    pub live: AtomicBool,
    pub charts: Mutex<charts::Cache>,
}
pub(super) struct Request {
    pub call: Call,
    pub transferred: Option<Arc<charts::Data>>,
    pub client: String,
    pub session: Arc<Session>,
    pub cancelled: Arc<AtomicBool>,
    pub arrived: Instant,
    pub reply: SyncSender<Reply>,
}
pub(super) enum Reply {
    Plain(Answer),
    Work(Box<analysis::Job>),
}
impl Request {
    pub fn finish(&self, result: Answer) -> bool {
        self.reply.try_send(Reply::Plain(result)).is_ok()
    }
    pub fn reject(&self, reason: &str) {
        self.finish(Err(reason.to_owned()));
    }
    pub fn expired(&self) -> bool {
        !self.session.live.load(Relaxed)
            || self.cancelled.load(Relaxed)
            || self.arrived.elapsed() >= PROMPT_TTL
    }
}
pub(super) struct Server {
    key: String,
    marker: PathBuf,
    stop: Arc<AtomicBool>,
    pub incoming: Receiver<Request>,
}
impl Server {
    pub fn id(&self) -> &str {
        &self.key[..16]
    }
    pub fn start(ctx: &CanvasContext, dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        let key = token()?;
        let secret = token()?;
        let listener = ListenerOptions::new().name(name(&key)?).create_sync()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                format!("/tmp/qingban-gpui-{key}.sock"),
                fs::Permissions::from_mode(0o600),
            )?;
        }
        let marker = dir.join(format!("{key}.instance"));
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(secret.as_bytes())?;
        temp.persist_noclobber(&marker)?;
        let (tx, incoming) = mpsc::sync_channel(32);
        let server = Self {
            key,
            marker,
            stop: Arc::default(),
            incoming,
        };
        let ctx = ctx.waker();
        let stop = server.stop.clone();
        thread::Builder::new()
            .name("mcp-local".into())
            .spawn(move || {
                let limit = Arc::new(());
                while !stop.load(Relaxed) {
                    let Ok(stream) = listener.accept() else { break };
                    if stop.load(Relaxed) {
                        break;
                    }
                    if Arc::strong_count(&limit) > 24 {
                        continue;
                    }
                    let (tx, ctx, stop, secret, guard) = (
                        tx.clone(),
                        ctx.clone(),
                        stop.clone(),
                        secret.clone(),
                        limit.clone(),
                    );
                    let _ = thread::Builder::new()
                        .name("mcp-session".into())
                        .spawn(move || {
                            let _guard = guard;
                            let session = Arc::new(Session {
                                live: AtomicBool::new(true),
                                charts: Mutex::default(),
                            });
                            let _ = serve(stream, &secret, &tx, &ctx, &session, &stop);
                            session.live.store(false, Relaxed);
                            ctx.request_repaint();
                        });
                }
            })?;
        Ok(server)
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        let _ = fs::remove_file(&self.marker);
        // Wake a blocking accept without a polling thread or periodic UI timer.
        if let Ok(addr) = name(&self.key) {
            let _ = Stream::connect(addr);
        }
    }
}

fn serve(
    stream: Stream,
    secret: &str,
    tx: &SyncSender<Request>,
    ctx: &Wake,
    session: &Arc<Session>,
    stop: &Arc<AtomicBool>,
) -> Result<()> {
    let stream = Arc::new(stream);
    let mut reader = BufReader::new(&*stream);
    let writer = Arc::new(Writer(stream.clone(), Mutex::new(())));
    let _ = stream.set_recv_timeout(Some(Duration::from_secs(5)));
    let Some(hello) = line(&mut reader)? else {
        return Ok(());
    };
    ensure!(
        hello.strip_suffix(b"\n") == Some(secret.as_bytes()),
        "无效的本地连接"
    );
    let _ = stream.set_recv_timeout(None);
    let inflight = Arc::new(Mutex::new(HashMap::<u64, Arc<AtomicBool>>::new()));
    while let Some(data) = line(&mut reader)? {
        if stop.load(Relaxed) {
            break;
        }
        let (seq, client, call, transferred) = match serde_json::from_slice::<Packet>(&data)? {
            Packet::Cancel(seq) => {
                if let Some(flag) = inflight.lock().unwrap().get(&seq) {
                    flag.store(true, Relaxed);
                    ctx.request_repaint();
                }
                continue;
            }
            Packet::Request(seq, client, call) => (seq, client, call, None),
            Packet::CheckChart(seq, id) => {
                let result: Answer = session
                    .charts
                    .lock()
                    .unwrap()
                    .chart(&id)
                    .map(|_| Value::Null)
                    .map_err(|e| e.to_string());
                writer.send(&(seq, result))?;
                continue;
            }
            Packet::FetchChart(seq, id) => {
                let result: Answer = session
                    .charts
                    .lock()
                    .unwrap()
                    .chart(&id)
                    .and_then(|chart| Ok(serde_json::to_value(chart.as_ref())?))
                    .map_err(|e| e.to_string());
                writer.send(&(seq, result))?;
                continue;
            }
            Packet::TransferChart(seq, client, call, data) => {
                ensure!(matches!(call, Call::InsertChart(_)), "仅允许传送图表");
                (seq, client, call, Some(Arc::from(data)))
            }
            Packet::Bye => break,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut pending = inflight.lock().unwrap();
            ensure!(
                pending.len() < MAX_PENDING && !pending.contains_key(&seq),
                "请求过多"
            );
            pending.insert(seq, cancel.clone());
        }
        let (reply, rx) = mpsc::sync_channel(1);
        let req = Request {
            call,
            transferred,
            client: clean(&client, 64),
            session: session.clone(),
            cancelled: cancel.clone(),
            arrived: Instant::now(),
            reply,
        };
        if let Err(e) = req.call.validate() {
            req.reject(&e.to_string());
        } else if let Err(e) = tx.try_send(req) {
            let (mpsc::TrySendError::Full(req) | mpsc::TrySendError::Disconnected(req)) = e;
            req.reject("轻办忙，请稍后重试");
        } else {
            ctx.request_repaint();
        }
        let (writer, pending, client) = (writer.clone(), inflight.clone(), session.clone());
        thread::Builder::new()
            .name("mcp-request".into())
            .spawn(move || {
                let result = match rx.recv_timeout(Duration::from_secs(60)) {
                    Ok(Reply::Plain(value)) => value,
                    Ok(Reply::Work(job)) => job.run().map_err(|e| format!("{e:#}")),
                    Err(_) => Err("轻办未响应或用户未及时授权".to_owned()),
                };
                let result = if cancel.load(Relaxed) || !client.live.load(Relaxed) {
                    Err("请求已取消".to_owned())
                } else if let Err(e) = &result {
                    Err(e.chars().take(2000).collect())
                } else if serde_json::to_vec(&result).map_or(true, |s| s.len() > MAX_RESULT) {
                    Err("结果过长，请缩小范围、预览行数或先聚合".to_owned())
                } else {
                    result
                };
                if writer.send(&(seq, result)).is_err() {
                    client.live.store(false, Relaxed);
                }
                pending.lock().unwrap().remove(&seq);
            })?;
    }
    Ok(())
}

type Waiting = Arc<Mutex<HashMap<u64, SyncSender<Answer>>>>;
struct Connection {
    tx: Writer,
    pending: Waiting,
    closed: Arc<AtomicBool>,
}
impl Connection {
    fn connect(key: &str, path: &Path) -> Result<Self> {
        let secret = fs::read_to_string(path)?;
        ensure!(
            secret.len() == 32 && secret.bytes().all(|b| b.is_ascii_hexdigit()),
            "无效的轻办实例"
        );
        let mut stream = Stream::connect(name(key)?)?;
        writeln!(stream, "{secret}")?;
        let stream = Arc::new(stream);
        let conn = Self {
            tx: Writer(stream.clone(), Mutex::new(())),
            pending: Default::default(),
            closed: Arc::default(),
        };
        let pending = conn.pending.clone();
        let closed = conn.closed.clone();
        thread::Builder::new()
            .name("mcp-replies".into())
            .spawn(move || {
                let mut reader = BufReader::new(&*stream);
                while let Ok(Some(data)) = line(&mut reader) {
                    let Ok((id, value)) = serde_json::from_slice::<(u64, Answer)>(&data) else {
                        break;
                    };
                    if let Some(tx) = pending.lock().unwrap().remove(&id) {
                        let _ = tx.try_send(value);
                    }
                }
                closed.store(true, Relaxed);
                pending.lock().unwrap().clear();
            })?;
        Ok(conn)
    }
    fn call(&self, client: &str, call: Call, stop: &AtomicBool) -> Answer {
        let seconds = match call {
            Call::ListWorkbooks {} | Call::ListChartTargets {} => 5,
            Call::RequestAccess { .. } | Call::InsertChart(_) => 55,
            _ => 120,
        };
        self.exchange(stop, seconds, None, |id| {
            Packet::Request(id, client.to_owned(), call)
        })
    }
    fn exchange(
        &self,
        stop: &AtomicBool,
        seconds: u64,
        origin: Option<(&Connection, &str)>,
        packet: impl FnOnce(u64) -> Packet,
    ) -> Answer {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Relaxed);
        self.send_and_wait(stop, seconds, origin, id, packet(id))
    }
    fn send_and_wait(
        &self,
        stop: &AtomicBool,
        seconds: u64,
        origin: Option<(&Connection, &str)>,
        id: u64,
        packet: Packet,
    ) -> Answer {
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending.lock().unwrap().insert(id, tx);
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let result = if !stop.load(Relaxed) && self.tx.send(&packet).is_ok() {
            loop {
                match rx.recv_timeout(Duration::from_millis(150)) {
                    Ok(value) => break value,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Err(CLOSED.into()),
                    Err(_) if stop.load(Relaxed) || Instant::now() >= deadline => {
                        let _ = self.tx.send(&Packet::Cancel(id));
                        break Err("请求已取消或超时".into());
                    }
                    Err(_) => {
                        // The chart may come from a different desktop. Do
                        // not keep an approval open there after the original
                        // selection, grant or connection has gone away.
                        if let Some((source, chart)) = origin
                            && let Err(e) = source
                                .exchange(stop, 2, None, |n| Packet::CheckChart(n, chart.into()))
                        {
                            let _ = self.tx.send(&Packet::Cancel(id));
                            break Err(e);
                        }
                    }
                }
            }
        } else {
            Err(CLOSED.into())
        };
        self.pending.lock().unwrap().remove(&id);
        result
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.tx.send(&Packet::Bye);
    }
}

#[derive(Default)]
pub(super) struct Bridge {
    peers: Mutex<HashMap<String, Arc<Connection>>>,
}
impl Bridge {
    fn discover(&self, dir: &Path) -> Vec<(String, Arc<Connection>)> {
        let mut peers = self.peers.lock().unwrap();
        peers.retain(|key, c| {
            !c.closed.load(Relaxed) && dir.join(format!("{key}.instance")).is_file()
        });
        if let Ok(files) = fs::read_dir(dir) {
            for entry in files.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "instance") {
                    continue;
                }
                let Some(key) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if key.len() != 32
                    || !key.bytes().all(|b| b.is_ascii_hexdigit())
                    || peers.contains_key(key)
                {
                    continue;
                }
                if let Ok(conn) = Connection::connect(key, &path) {
                    peers.insert(key.into(), Arc::new(conn));
                }
            }
        }
        let mut all = peers
            .iter()
            .map(|(k, v)| (k[..16].to_owned(), v.clone()))
            .collect::<Vec<_>>();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }
    pub fn call(&self, dir: &Path, client: &str, call: Call, stop: &AtomicBool) -> Answer {
        call.validate().map_err(|e| e.to_string())?;
        let peers = self.discover(dir);
        if matches!(call, Call::ListChartTargets {}) {
            let mut targets = vec![];
            let mut connected = false;
            for (_, conn) in peers {
                if let Ok(v) = conn.call(client, call.clone(), stop)
                    && let Some(items) = v["targets"].as_array()
                {
                    connected = true;
                    targets.extend_from_slice(items);
                }
            }
            return Ok(json!({"connected":connected,"targets":targets,
                "hint":"按文件名和路径核对 target_id，多个同名目标请询问用户。PPTX 须指定 slide（从 1 开始）。不接受文件路径。"}));
        }
        if matches!(call, Call::ListWorkbooks {}) {
            let mut books = vec![];
            let mut connected = 0;
            for (_, conn) in peers {
                if let Ok(v) = conn.call(client, call.clone(), stop)
                    && let Some(items) = v["workbooks"].as_array()
                {
                    connected += 1;
                    books.extend_from_slice(items);
                }
            }
            let hint = if connected == 0 {
                "请先打开轻办，在右上角 MCP 中启用本机连接。"
            } else if books.is_empty() {
                "请在轻办中打开 XLSX 或 CSV。"
            } else {
                "按颜色或编号选择区域。若已有 access，直接复用 grant_id。仅在所需范围未授权时调用 request_access。"
            };
            return Ok(json!({"connected":connected>0,"workbooks":books,"hint":hint}));
        }
        let conn = if let Some(target) = call.target() {
            let prefix = target.split_once('/').ok_or("无效的工作簿或授权标识")?.0;
            &peers.iter().find(|(key, _)| key == prefix).ok_or(CLOSED)?.1
        } else {
            match peers.as_slice() {
                [] => return Err("请先在轻办中启用本机 MCP".into()),
                [(_, conn)] => conn,
                _ => {
                    return Err("有多个轻办窗口，请先调用 list_workbooks 并指定 workbook_id".into());
                }
            }
        };
        if let Call::InsertChart(c) = &call {
            let source = c.chart_id.split_once('/').ok_or("图表标识无效")?.0;
            let from = &peers.iter().find(|(key, _)| key == source).ok_or(CLOSED)?.1;
            if !Arc::ptr_eq(from, conn) {
                let chart = c.chart_id.clone();
                let data =
                    from.exchange(stop, 5, None, |id| Packet::FetchChart(id, chart.clone()))?;
                let data = serde_json::from_value(data).map_err(|_| "图表数据无效")?;
                return conn.exchange(stop, 55, Some((from, &chart)), |id| {
                    Packet::TransferChart(id, client.to_owned(), call, data)
                });
            }
        }
        conn.call(client, call, stop)
    }
}
