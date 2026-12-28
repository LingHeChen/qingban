use super::*;
use std::fs;

fn edit(tab: &mut Tab, s: &str) {
    let Body::Markdown(doc) = &mut tab.body else {
        unreachable!()
    };
    doc.text = s.into();
    tab.view.changed = true;
    tab.record();
}
fn write_now(manager: &mut Manager, tab: &Tab) {
    let now = Instant::now();
    manager.live.entry(tab.id).or_default().manual = true;
    manager.tick(std::slice::from_ref(tab), false, now);
    assert!(
        manager.saving.is_some(),
        "{:?}",
        manager.live[&tab.id].error
    );
    finish(manager);
    let live = &manager.live[&tab.id];
    assert_eq!(live.backed, Some(revision(tab)), "{:?}", live.error);
}
fn finish(manager: &mut Manager) {
    let end = Instant::now() + Duration::from_secs(40);
    while manager.saving.is_some() {
        manager.finish(Instant::now());
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
}

#[test]
fn unsaved_local_copy_is_private_until_restart_and_never_overwrites_its_origin() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ctx = CanvasContext::default();
    let root = dir.path().join("Recovery.noindex");
    let path = dir.path().join("记录.md");
    fs::write(&path, "before")?;
    let mut app = App::new(&ctx);
    app.recovery = Manager::at(root.clone());
    app.open(path.clone())?;
    edit(&mut app.tabs[0], "changed");
    let time = Instant::now();
    assert_eq!(app.recovery.tick(&app.tabs, true, time), Some(QUIET));
    assert!(app.recovery.saving.is_none());
    app.recovery.tick(&app.tabs, true, time + QUIET);
    finish(&mut app.recovery);
    assert_eq!(app.recovery.status(&app.tabs[0]), Some("未保存 · 已备份"));
    assert_eq!(app.tabs[0].states.len(), 2);
    assert!(app.tabs[0].dirty());
    assert!(store::scan(&root).is_empty());
    drop(app);
    let mut fresh = App::new(&ctx);
    fresh.recovery = Manager::at(root.clone());
    let mut shell = crate::shell::Shell::new()?;
    let model = fresh.model(830, 555);
    assert_eq!(model.recoverable, 1);
    shell.present(model)?;
    shell.click("recovery", "")?;
    fresh.action(&ctx, "recovery", "");
    assert!(fresh.prompt == Some(Prompt::Recovery));
    let entry = fresh.recovery.found[0].clone();
    fresh.recovery.restore(entry)?;
    let job = fresh.recovery.reading.take().unwrap();
    fresh.show_recovered(job)?;
    let tab = &fresh.tabs[0];
    assert!(tab.dirty() && tab.path.is_none() && fresh.home.files.recent.is_empty());
    assert_eq!(tab.body.bytes()?, b"changed");
    let alias = dir.path().join("别名.md");
    fs::hard_link(&path, &alias)?;
    assert!(fresh.check_target(&path, None).is_err());
    assert!(fresh.check_target(&alias, None).is_err());
    assert!(fresh.check_target(&root.join("copy.md"), None).is_err());
    assert!(fresh.save_to(0, path.clone(), true, None).is_err());
    let target = dir.path().join("new.md");
    assert!(fresh.save_to(0, target.clone(), true, None)?);
    assert_eq!(fs::read_to_string(path)?, "before");
    assert_eq!(fs::read_to_string(target)?, "changed");
    assert!(fs::read_dir(root)?.next().is_none());
    Ok(())
}

#[test]
fn late_writers_cannot_recreate_discarded_drafts_and_bad_checksums_do_not_open() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut manager = Manager::at(dir.path().into());
    let mut tab = Tab::new(
        3,
        "简报.md".into(),
        None,
        Body::read(Kind::Markdown, vec![])?,
    );
    edit(&mut tab, "v1");
    assert!(
        manager
            .tick(std::slice::from_ref(&tab), false, Instant::now())
            .is_none()
    );
    write_now(&mut manager, &tab);
    edit(&mut tab, "v2");
    manager.live.get_mut(&3).unwrap().manual = true;
    manager.tick(std::slice::from_ref(&tab), false, Instant::now());
    manager.clear(tab.id);
    finish(&mut manager);
    assert!(fs::read_dir(dir.path())?.next().is_none());
    write_now(&mut manager, &tab);
    tab.undo(false);
    tab.undo(false);
    manager.tick(std::slice::from_ref(&tab), true, Instant::now());
    assert!(fs::read_dir(dir.path())?.next().is_none());
    tab.undo(true);
    write_now(&mut manager, &tab);
    let live = &manager.live[&3];
    fs::write(
        live.record
            .as_ref()
            .unwrap()
            .payload
            .path(live.lease.as_ref().unwrap())?,
        b"vX",
    )?;
    drop(manager);
    let mut manager = Manager::at(dir.path().into());
    let entry = manager.found[0].clone();
    manager.restore(entry.clone())?;
    let job = manager.reading.take().unwrap();
    assert!(job.task.join().unwrap().is_err());
    assert!(manager.discard(&entry).is_err());
    drop(job.lease);
    manager.discard(&entry)?;
    assert!(fs::read_dir(dir.path())?.next().is_none());
    Ok(())
}

#[test]
fn all_document_types_roundtrip_including_rotated_pdf_and_empty_csv() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut manager = Manager::at(dir.path().into());
    for kind in Kind::ALL {
        let (label, bytes) = kind.example();
        let mut body = Body::read(kind, bytes.to_vec())?;
        if let Body::Pdf(p) = &mut body {
            p.pages[0].rotate();
        }
        if let Body::Sheet(b) = &mut body {
            assert!(b.sheets[0].set((42, 3), "多行\n内容".into()));
        }
        let mut tab = Tab::new(1, label.into(), None, body);
        tab.saved = None;
        write_now(&mut manager, &tab);
        let live = &manager.live[&1];
        let restored =
            Restored::read(live.lease.as_ref().unwrap(), live.record.as_ref().unwrap())?.body()?;
        assert!(restored.kind() == kind);
        match (restored, &tab.body) {
            (Body::Pdf(new), Body::Pdf(old)) => {
                assert_eq!(new.pages.len(), old.pages.len());
                assert_eq!(new.pages[0].size(), old.pages[0].size());
            }
            (Body::Sheet(b), _) => assert_eq!(b.sheets[0].input((42, 3)), "多行\n内容"),
            _ => {}
        }
        manager.clear(1);
    }
    let mut tab = Tab::new(1, "empty.csv".into(), None, Body::read(Kind::Csv, vec![])?);
    tab.saved = None;
    write_now(&mut manager, &tab);
    Ok(())
}

fn paged_roundtrip(mut book: Book, row: usize) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut manager = Manager::at(dir.path().into());
    assert!(book.is_large());
    let kind = book.kind();
    assert!(book.sheets[0].set((row, 1), "新值\n另起一行".into()));
    assert!(book.sheets[0].set((1, 0), String::new()));
    let mut tab = Tab::new(2, format!("记录.{}", kind.ext()), None, Body::Sheet(book));
    tab.saved = None;
    let start = Instant::now();
    write_now(&mut manager, &tab);
    let first = &manager.live[&2];
    let base = first
        .record
        .as_ref()
        .unwrap()
        .base
        .as_ref()
        .unwrap()
        .path(first.lease.as_ref().unwrap())?;
    let before = start.elapsed();
    let Body::Sheet(b) = &mut tab.body else {
        unreachable!()
    };
    assert!(b.sheets[0].set((row, 2), "=A1+2".into()));
    tab.view.changed = true;
    tab.record();
    let start = Instant::now();
    write_now(&mut manager, &tab);
    let delta = start.elapsed();
    let live = &manager.live[&2];
    let lease = live.lease.as_ref().unwrap();
    let record = live.record.as_ref().unwrap();
    assert_eq!(record.base.as_ref().unwrap().path(lease)?, base);
    assert!(record.payload.bytes < 1024);
    let start = Instant::now();
    let Body::Sheet(b) = Restored::read(lease, record)?.body()? else {
        unreachable!()
    };
    eprintln!(
        "{} 恢复 {row} 行，底稿 {} B，增量 {} B，首次 {before:.2?}，增量 {delta:.2?}，恢复 {:.2?}",
        kind.ext(),
        base.metadata()?.len(),
        record.payload.bytes,
        start.elapsed()
    );
    assert_eq!(b.sheets[0].input((1, 0)), "");
    assert_eq!(b.sheets[0].input((row, 1)), "新值\n另起一行");
    assert_eq!(b.sheets[0].input((row, 2)), "=A1+2");
    assert_eq!(b.sheets[0].is_formula((row, 2)), kind == Kind::Sheet);
    assert_eq!(fs::read_dir(&lease.dir)?.count(), 4);
    Ok(())
}

#[test]
fn large_csv_uses_one_immutable_base_for_subsequent_backups() -> Result<()> {
    let bytes = "001,02,003\r\n".repeat(35_000).into_bytes();
    paged_roundtrip(Book::csv(bytes, &Default::default())?, 34_999)
}

#[test]
#[ignore = "requires a local generated, writable million-row XLSX fixture"]
fn million_row_backup_uses_only_changed_cells() -> Result<()> {
    let path = std::env::var_os("QB_RECOVERY_FIXTURE").context("需提供本机样例路径")?;
    paged_roundtrip(Book::open(Path::new(&path), &Default::default())?, 999_999)
}

#[test]
fn drafts_survive_ambiguous_or_unrepresentable_gbk_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut manager = Manager::at(dir.path().into());
    for kind in [Kind::Markdown, Kind::Csv] {
        let original = vec![0xd0, 0xd5, 0xc3, 0xfb, b',', b'1', b'\n'];
        let mut doc = Body::read(kind, original)?;
        match &mut doc {
            Body::Markdown(m) => {
                assert_eq!(m.encoding(), "GBK");
                m.text = "茅，🌏".into();
            }
            Body::Sheet(b) => {
                assert_eq!(b.sheets[0].input((0, 0)), "姓名");
                assert!(b.sheets[0].set((0, 0), "茅".into()));
            }
            _ => unreachable!(),
        }
        let mut tab = Tab::new(7, format!("示例.{}", kind.ext()), None, doc);
        tab.saved = None;
        write_now(&mut manager, &tab);
        let live = &manager.live[&7];
        let reopened =
            Restored::read(live.lease.as_ref().unwrap(), live.record.as_ref().unwrap())?.body()?;
        match (reopened, &tab.body) {
            (Body::Markdown(m), Body::Markdown(before)) => {
                assert_eq!(m.text, "茅，🌏");
                assert_eq!(before.encoding(), "GBK");
            }
            (Body::Sheet(b), _) => assert_eq!(b.sheets[0].input((0, 0)), "茅"),
            _ => unreachable!(),
        }
        manager.clear(tab.id);
    }
    Ok(())
}
