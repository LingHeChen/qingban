use super::*;
use transport::{Reply, Request, Session};

#[derive(Clone)]
pub(super) struct Target {
    pub id: String,
    pub tab: usize,
    pub name: String,
    pub path: Option<PathBuf>,
    pub sheet: String,
    pub index: usize,
    pub areas: Vec<Area>,
    pub active: Area,
    pub rows: Option<Arc<Vec<usize>>>,
    revision: u64,
    modified: Option<SystemTime>,
    dirty: bool,
    cell: String,
}
impl Target {
    pub fn from(tab: &Tab, instance: &str) -> Option<Self> {
        let Body::Sheet(book) = &tab.body else {
            return None;
        };
        let grid = &tab.view.grid;
        let sheet = book.sheets.get(tab.view.index)?;
        Some(Self {
            id: format!("{instance}/{}", tab.id),
            tab: tab.id,
            name: tab.name.clone(),
            path: tab.path.clone(),
            sheet: sheet.name.clone(),
            index: tab.view.index,
            areas: grid.areas(),
            active: grid.active_area(),
            rows: grid.rows(),
            revision: tab.states[tab.at].revision,
            modified: tab.modified,
            dirty: tab.dirty(),
            cell: address(grid.physical(grid.at)),
        })
    }
    pub fn map(&self) -> Option<&[usize]> {
        self.rows.as_deref().map(Vec::as_slice)
    }
    fn valid(&self, tabs: &[Tab], selection: bool) -> bool {
        let Some(t) = tabs.iter().find(|t| t.id == self.tab) else {
            return false;
        };
        let Body::Sheet(book) = &t.body else {
            return false;
        };
        if t.path != self.path
            || t.modified != self.modified
            || t.states[t.at].revision != self.revision
            || t.dirty() != self.dirty
            || t.view.index != self.index
            || book
                .sheets
                .get(self.index)
                .is_none_or(|s| s.name != self.sheet)
        {
            return false;
        }
        if !selection {
            return true;
        }
        let g = &t.view.grid;
        self.areas == g.areas()
            && match (self.rows.as_ref(), g.rows()) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, &b),
                _ => false,
            }
    }
    pub fn selection(&self, items: &[Area]) -> Vec<Value> {
        items
            .iter()
            .map(|&a| selection_json(a, self.active, self.map()))
            .collect()
    }
    fn describe(&self, active: bool) -> Value {
        json!({"workbook_id":self.id,"name":self.name,"path":self.path.as_deref().map(|p|p.to_string_lossy()),
            "active":active,"sheet":self.sheet,"sheet_index":self.index+1,"modified":self.dirty,
            "active_cell":(!self.areas.is_empty()).then_some(&self.cell),
            "projected":self.rows.is_some(),"selections":self.selection(&self.areas)})
    }
}
/// A display name is never an identity. Full control belongs to the actual
/// open transport, and is never persisted or selectable by a remote tool.
pub(super) struct Client {
    pub session: Arc<Session>,
    pub label: String,
    pub number: usize,
    trust: Option<Arc<AtomicBool>>,
}
impl Client {
    pub fn trusted(&self) -> bool {
        self.session.live.load(Relaxed)
            && self.trust.as_ref().is_some_and(|stop| !stop.load(Relaxed))
    }
}

pub(super) struct Pending {
    pub full: bool,
    pub client_number: usize,
    pub request: Request,
    pub targets: Vec<Target>,
    pub index: usize,
    pub scope: Scope,
    pub allowed: Vec<Area>,
    pub picked: Vec<Area>,
}
impl Pending {
    pub fn target(&self) -> &Target {
        &self.targets[self.index]
    }
    pub fn expired(&self, tabs: &[Tab]) -> bool {
        self.request.expired() || !self.target().valid(tabs, true)
    }
    pub fn choose(&mut self, i: usize) -> Result<()> {
        let Call::RequestAccess { selections, .. } = &self.request.call else {
            unreachable!()
        };
        let target = &self.targets[i];
        let chosen = choose_areas(&target.areas, selections)?;
        if self.scope == Scope::Selection {
            ensure!(!chosen.is_empty(), "当前没有可用选区");
        }
        self.index = i;
        self.allowed = chosen.clone();
        self.picked = chosen;
        Ok(())
    }
}
pub(super) struct Grant {
    pub full: bool,
    pub id: String,
    pub client: String,
    pub target: Target,
    pub scope: Scope,
    pub areas: Vec<Area>,
    pub session: Arc<Session>,
    pub revoked: Arc<AtomicBool>,
    pub columns: ColumnCache,
}
impl Drop for Grant {
    fn drop(&mut self) {
        self.columns.revoke(&self.revoked);
        self.session.charts.lock().unwrap().prune();
    }
}
impl Grant {
    fn valid(&self, tabs: &[Tab]) -> bool {
        self.session.live.load(Relaxed)
            && !self.revoked.load(Relaxed)
            && self.target.valid(tabs, self.scope == Scope::Selection)
    }
    fn describe(&self) -> Value {
        json!({"mode":if self.full{"full_control"}else{"explicit"},"grant_id":self.id,"scope":self.scope,"workbook_id":self.target.id,"name":self.target.name,
            "sheet":self.target.sheet, "selections":self.target.selection(&self.areas),
            "instructions": if self.full {
                "完全控制已由用户开启。此连接可读取全部已打开表格及当前选区。用 data 读取整本，或按颜色和编号读取选区。切换表格或选区后重新 list_workbooks 查看当前范围，无需重复申请。"
            }else if self.scope==Scope::Workbook {
                "使用 qb.read('data')，可指定 sheet 和 header。只读，通过 release_access 结束。"
            }else{
                "只读选区。qb.read('s1') 或 qb.read('蓝色') 使用原列字母，首行默认为数据，指定 header=1 才用选区首行作表头。改变选区将撤销授权。"
            }
        })
    }
}

impl Agent {
    pub fn load(ctx: &CanvasContext) -> Self {
        let mut agent = Self::default();
        if !home::isolated() && paths().join("enabled").is_file() {
            match transport::Server::start(ctx, &paths()) {
                Ok(server) => agent.server = Some(server),
                Err(e) => agent.notice = Some(format!("启动失败 · {e}")),
            }
        }
        agent
    }
    pub(super) fn enable(&mut self, ctx: &CanvasContext, enable: bool) -> Result<()> {
        if enable {
            let server = transport::Server::start(ctx, &paths())?;
            if !home::isolated() {
                std::fs::write(paths().join("enabled"), b"1")?;
            }
            self.server = Some(server);
        } else {
            self.grants.clear();
            self.clients.clear();
            self.confirming = None;
            self.deny("用户关闭了 MCP");
            self.last_request = None;
            self.server = None;
            if !home::isolated() {
                let marker = paths().join("enabled");
                if marker.exists() {
                    std::fs::remove_file(marker)?;
                }
            }
        }
        Ok(())
    }
    pub fn enabled(&self) -> bool {
        self.server.is_some()
    }
    pub fn granted(&self) -> bool {
        !self.grants.is_empty() || self.full_control()
    }
    pub fn full_control(&self) -> bool {
        self.clients.iter().any(Client::trusted)
    }

    pub(super) fn trust(&mut self, number: usize, flag: Option<Arc<AtomicBool>>) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.number == number) {
            c.trust = flag;
            self.grants.retain(|g| !Arc::ptr_eq(&c.session, &g.session));
        }
        self.confirming = None;
    }

    fn refresh(&mut self, tabs: &[Tab]) {
        self.clients.retain(|c| c.session.live.load(Relaxed));
        if self
            .confirming
            .is_some_and(|n| !self.clients.iter().any(|c| c.number == n))
        {
            self.confirming = None;
        }
        let Some(server) = &self.server else { return };
        self.grants.retain_mut(|g| {
            if !g.full {
                return g.valid(tabs);
            }
            if !self
                .clients
                .iter()
                .any(|c| c.trusted() && Arc::ptr_eq(&c.session, &g.session))
            {
                return false;
            }
            // Keep the handle, replace the snapshot. Jobs against the old
            // coordinates cannot deliver a stale result for a reused colour.
            if !g.target.valid(tabs, true) {
                let Some(target) = tabs
                    .iter()
                    .find(|t| t.id == g.target.tab)
                    .and_then(|t| Target::from(t, server.id()))
                else {
                    return false;
                };
                g.columns.revoke(&g.revoked);
                g.session.charts.lock().unwrap().prune();
                g.revoked = Arc::default();
                g.areas = target.areas.clone();
                g.target = target;
            }
            true
        });
    }

    fn handle(
        &mut self,
        req: Request,
        tabs: &[Tab],
        current: Option<usize>,
        can_prompt: bool,
        wake: Wake,
    ) -> Result<()> {
        let instance = self.server.as_ref().context("未开启 MCP")?.id();
        let selected = current.and_then(|i| tabs.get(i)).map(|t| t.id);
        let books = || tabs.iter().filter_map(|t| Target::from(t, instance));
        ensure!(!req.expired(), "请求已过期");
        let trusted = if let Some(c) = self
            .clients
            .iter()
            .find(|c| Arc::ptr_eq(&c.session, &req.session))
        {
            c.trusted()
        } else {
            self.next_client += 1;
            self.clients.push(Client {
                session: req.session.clone(),
                label: req.client.clone(),
                number: self.next_client,
                trust: None,
            });
            false
        };
        let own = |g: &&Grant| Arc::ptr_eq(&g.session, &req.session);
        if trusted
            && matches!(
                req.call,
                Call::ListWorkbooks {} | Call::RequestAccess { .. }
            )
        {
            for t in books() {
                if !self
                    .grants
                    .iter()
                    .filter(own)
                    .any(|g| g.target.tab == t.tab)
                {
                    self.grants.push(Grant {
                        full: true,
                        id: format!("{instance}/{}", token()?),
                        client: req.client.clone(),
                        scope: Scope::Workbook,
                        areas: t.areas.clone(),
                        target: t,
                        session: req.session.clone(),
                        revoked: Arc::default(),
                        columns: self.columns.clone(),
                    });
                }
            }
        }
        match &req.call {
            Call::ListChartTargets {} => {
                req.finish(Ok(charts::targets(tabs, instance, selected)));
            }
            Call::InsertChart(_) => {
                ensure!(
                    can_prompt && self.pending.is_none() && self.insertion.is_none(),
                    "轻办正在处理其他对话框，请稍后再请求插入"
                );
                self.insertion = Some(charts::Pending::new(req, tabs, instance, wake)?);
            }
            Call::ListWorkbooks {} => {
                let items: Vec<_> = books()
                    .map(|t| {
                        let mut book = t.describe(Some(t.tab) == selected);
                        book["access"] = self
                            .grants
                            .iter()
                            .filter(own)
                            .find(|g| g.target.tab == t.tab)
                            .map_or(Value::Null, Grant::describe);
                        book
                    })
                    .collect();
                req.finish(Ok(json!({"workbooks":items})));
            }
            Call::RequestAccess {
                workbook_id,
                scope,
                selections,
                ..
            } => {
                let mut targets: Vec<_> = books()
                    .filter(|t| workbook_id.as_ref().is_none_or(|id| *id == t.id))
                    .collect();
                ensure!(
                    !targets.is_empty(),
                    "未找到已打开的工作簿，请先调用 list_workbooks"
                );
                if workbook_id.is_none() && !selections.is_empty() && targets.len() > 1 {
                    bail!("有多个工作簿，请为选区指定 workbook_id");
                }
                targets.sort_by_key(|t| Some(t.tab) != selected);
                if trusted {
                    let g = self
                        .grants
                        .iter()
                        .filter(own)
                        .find(|g| g.target.tab == targets[0].tab)
                        .context("工作簿已关闭")?;
                    choose_areas(&g.areas, selections)?;
                    req.finish(Ok(g.describe()));
                    return Ok(());
                }
                let client_number = self
                    .clients
                    .iter()
                    .find(|c| Arc::ptr_eq(&c.session, &req.session))
                    .context("连接已关闭")?
                    .number;
                let mut pending = Pending {
                    client_number,
                    full: false,
                    scope: *scope,
                    request: req,
                    targets,
                    index: 0,
                    allowed: vec![],
                    picked: vec![],
                };
                pending.choose(0)?;
                // Retrying an already approved request should not prompt again.
                if let Some(grant) = self.grants.iter().find(|g| {
                    Arc::ptr_eq(&g.session, &pending.request.session)
                        && g.target.tab == pending.target().tab
                        && g.scope == pending.scope
                        && (g.scope == Scope::Workbook
                            || (g.areas.len() == pending.allowed.len()
                                && pending.allowed.iter().all(|a| g.areas.contains(a))))
                }) {
                    pending.request.finish(Ok(grant.describe()));
                    return Ok(());
                }
                ensure!(
                    can_prompt && self.pending.is_none() && self.insertion.is_none(),
                    "轻办正在处理其他对话框，请稍后再请求授权"
                );
                ensure!(
                    self.last_request
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(2)),
                    "请勿重复发起授权请求"
                );
                self.last_request = Some(Instant::now());
                self.pending = Some(pending);
            }
            Call::ReleaseAccess { grant_id } => {
                let i = self
                    .grants
                    .iter()
                    .position(|g| own(&g) && g.id == *grant_id)
                    .context("授权不存在或已撤销")?;
                self.grants.remove(i);
                req.finish(Ok(json!({"released":true,"full_control":trusted})));
            }
            _ => {
                let g = self
                    .grants
                    .iter()
                    .filter(own)
                    .find(|g| Some(g.id.as_str()) == req.call.target())
                    .context(
                        "授权不存在、已撤销或属于其他连接。请用 request_access 请求用户授权",
                    )?;
                let tab = tabs
                    .iter()
                    .find(|t| t.id == g.target.tab)
                    .context("工作簿已关闭")?;
                let Body::Sheet(book) = &tab.body else {
                    bail!("不是工作簿")
                };
                ensure!(g.valid(tabs), "工作簿已变化，请重新授权");
                let job = analysis::Job::new(g, book, &req, self.busy.clone())?;
                let _ = req.reply.try_send(Reply::Work(Box::new(job)));
            }
        }
        Ok(())
    }
    pub(super) fn deny(&mut self, why: &str) {
        if let Some(p) = self.insertion.take() {
            p.request.reject(why);
        }
        if let Some(p) = self.pending.take() {
            p.request.reject(why);
            self.last_request = Some(Instant::now());
        }
    }
    pub(super) fn allow(&mut self, tabs: &[Tab]) -> Result<()> {
        let p = self.pending.as_ref().context("请求已结束")?;
        ensure!(!p.expired(tabs), "请求已过期或工作表已变化");
        ensure!(
            p.full || p.scope == Scope::Workbook || !p.picked.is_empty(),
            "请先选择授权的区域"
        );
        let id = format!(
            "{}/{}",
            self.server.as_ref().context("MCP 关闭")?.id(),
            token()?
        );
        let grant = Grant {
            full: p.full,
            id,
            client: p.request.client.clone(),
            target: p.target().clone(),
            scope: if p.full { Scope::Workbook } else { p.scope },
            areas: if p.full {
                p.target().areas.clone()
            } else if p.scope == Scope::Selection {
                p.picked.clone()
            } else {
                vec![]
            },
            session: p.request.session.clone(),
            columns: self.columns.clone(),
            revoked: if p.full {
                Arc::default()
            } else {
                p.request.cancelled.clone()
            },
        };
        ensure!(p.request.finish(Ok(grant.describe())), "Agent 已取消请求");
        if p.full {
            self.trust(p.client_number, Some(p.request.cancelled.clone()));
        } else {
            self.grants.retain(|g| {
                !Arc::ptr_eq(&g.session, &grant.session) || g.target.tab != grant.target.tab
            });
        }
        self.grants.push(grant);
        self.pending = None;
        Ok(())
    }
}
impl App {
    pub(in crate::editor) fn poll_agent(&mut self, ctx: &CanvasContext) {
        let agent = &mut self.agent;
        if agent.server.is_none() {
            return;
        }
        agent.refresh(&self.tabs);
        let can_prompt = matches!(self.prompt, None | Some(Prompt::Agent))
            && agent.confirming.is_none()
            && self.preview.is_none()
            && !self.comparison.as_ref().is_some_and(|s| s.visible)
            && !self.io.saving()
            && !self.closing
            && !self.current.is_some_and(|i| {
                let v = &self.tabs[i].view;
                v.grid.preparing()
                    || v.presentation.is_some()
                    || v.merging()
                    || v.word_review.is_some()
            });
        if let Some(p) = &mut agent.insertion {
            if p.expired(&self.tabs) || (self.prompt != Some(Prompt::Access) && !can_prompt) {
                agent.deny("请求已取消、过期或文件、授权已变化");
                if self.prompt == Some(Prompt::Access) {
                    self.prompt = None;
                }
            } else if self.prompt != Some(Prompt::Access) {
                match p.poll() {
                    Ok(true) => {
                        self.prompt = Some(Prompt::Access);
                        ctx.send(HostCommand::Focus);
                        ctx.request_repaint();
                    }
                    Ok(false) => ctx.request_repaint_after(Duration::from_millis(500)),
                    Err(e) => agent.deny(&e.to_string()),
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        if let Some(p) = &agent.pending {
            if self.prompt != Some(Prompt::Access) || p.expired(&self.tabs) {
                agent.deny("请求已取消、过期或选区已变化");
                if self.prompt == Some(Prompt::Access) {
                    self.prompt = None;
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        for _ in 0..32 {
            let Ok(req) = agent.server.as_ref().unwrap().incoming.try_recv() else {
                break;
            };
            let error = req.reply.clone();
            if let Err(e) = agent.handle(req, &self.tabs, self.current, can_prompt, ctx.waker()) {
                let _ = error.try_send(Reply::Plain(Err(e.to_string())));
            } else if self.prompt != Some(Prompt::Access) && agent.pending.is_some() {
                self.prompt = Some(Prompt::Access);

                ctx.send(HostCommand::Focus);
                ctx.request_repaint();
            }
        }
    }
    pub(in crate::editor) fn validate_agent(&mut self) {
        self.agent.refresh(&self.tabs);
    }
}
