use super::*;
use crate::shell::{Node, Shell};

fn display(app: &App) -> std::rc::Rc<Node> {
    Shell::new().unwrap().present(app.model(830, 555)).unwrap()
}

fn click(app: &mut App, ctx: &CanvasContext, id: &str) {
    let mut shell = Shell::new().unwrap();
    let root = shell.present(app.model(830, 555)).unwrap();
    assert!(
        root.find(id).is_some(),
        "{id} missing from {}",
        root.label()
    );
    let (cmd, arg) = shell.click(id, "").unwrap();
    app.action(ctx, &cmd, &arg);
}

fn settle(app: &mut App, ctx: &CanvasContext) {
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(app.updates.stage, Stage::Checking(_)) {
        assert!(!app.updates.poll(ctx));
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
}

#[test]
fn startup_reminder_skip_and_manual_check_are_independent() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = Some(dir.path().join("test profile/updates.json"));
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    app.updates = Updates::new(prefs.clone(), update::fixture_release);
    assert!(display(&app).label().contains(update::CURRENT));
    app.updates.startup(&ctx);
    settle(&mut app, &ctx);
    app.updates.startup(&ctx);
    assert!(app.prompt.is_none());
    assert_eq!(app.updates.badge(), "增量更新 v0.6.3");
    click(&mut app, &ctx, "updates");
    let view = display(&app);
    assert!(view.label().contains("增量更新"));
    assert!(view.label().contains("更新说明"));
    assert!(view.find("dialog.update_download").is_some());
    assert!(view.find("dialog.update_install").is_none());
    click(&mut app, &ctx, "dialog.update_later");
    assert!(app.updates.badge().is_empty() && app.prompt.is_none());
    assert!(!prefs.as_ref().unwrap().exists());
    click(&mut app, &ctx, "updates");
    settle(&mut app, &ctx);
    click(&mut app, &ctx, "dialog.update_skip");
    app.updates = Updates::new(prefs.clone(), update::fixture_release);
    app.updates.startup(&ctx);
    settle(&mut app, &ctx);
    assert!(app.updates.badge().is_empty());
    assert!(matches!(app.updates.stage, Stage::Available));
    click(&mut app, &ctx, "updates");
    settle(&mut app, &ctx);
    assert!(display(&app).find("dialog.update_download").is_some());
    click(&mut app, &ctx, "dialog.update_auto");
    click(&mut app, &ctx, "dialog.cancel");
    app.updates = Updates::new(prefs, || Ok(None));
    app.updates.startup(&ctx);
    assert!(matches!(app.updates.stage, Stage::Idle));
    click(&mut app, &ctx, "help");
    click(&mut app, &ctx, "dialog.updates");
    settle(&mut app, &ctx);
    assert!(display(&app).label().contains("已是最新版本"));
    assert!(!app.update_details().automatic);
}

#[test]
fn full_package_stays_in_app_and_only_install_failure_offers_site() {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    app.updates = Updates::new(None, || Err(update::Error::Network));
    app.updates.startup(&ctx);
    settle(&mut app, &ctx);
    assert!(app.prompt.is_none() && app.updates.badge().is_empty());
    click(&mut app, &ctx, "updates");
    settle(&mut app, &ctx);
    assert_eq!(app.update_details().state, "offline");
    app.updates.check = || {
        let mut release = update::fixture_release()?.unwrap();
        assert!(release.switch_to_full());
        Ok(Some(release))
    };
    click(&mut app, &ctx, "dialog.update_check");
    settle(&mut app, &ctx);
    assert_eq!(app.update_details().state, "available");
    let view = display(&app);
    assert!(view.label().contains("完整更新"));
    assert!(view.label().contains("下载并重启安装"));
    assert!(view.find("dialog.update_download").is_some());
    assert!(view.find("dialog.update_site").is_none());
    app.updates.failed(&ctx, anyhow::anyhow!("下载超时"), false);
    assert!(display(&app).find("dialog.update_site").is_none());
    app.updates.failed(&ctx, anyhow::anyhow!("安装失败"), true);
    click(&mut app, &ctx, "dialog.update_site");
    let result = ctx.run(FrameInput::default(), |ctx| app.draw(ctx));
    assert!(result.commands.iter().any(|cmd| matches!(cmd, HostCommand::OpenLink(link) if link == "https://fuyaten.online/#work/qingban")));
}

#[test]
fn failed_delta_retries_full_once_and_hiding_defers_restart() {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    app.updates = Updates::new(None, update::fixture_release);
    app.updates.prepare = |r, _, progress| {
        progress(1, r.size());
        if r.deltas.is_empty() {
            anyhow::bail!("完整包下载中断");
        }
        anyhow::bail!("增量包校验失败");
    };
    click(&mut app, &ctx, "updates");
    settle(&mut app, &ctx);
    click(&mut app, &ctx, "dialog.update_download");
    assert!(app.updates.auto_install);
    click(&mut app, &ctx, "dialog.dialog_cancel");
    assert!(!app.updates.auto_install);
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(app.updates.stage, Stage::Downloading(_)) {
        assert!(!app.poll_updates(&ctx));
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
    let d = app.update_details();
    assert!(d.package.contains("已切换至完整更新"));
    assert_eq!(d.hint, "完整包下载中断");
    assert_eq!(d.state, "offline");
    assert!(app.prompt.is_none() && !app.updates.auto_install);
}

#[test]
fn background_progress_cancel_and_restart_guards() {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    app.action(&ctx, "new", "docx");
    app.tabs[0].view.changed = true;
    app.action(&ctx, "home", "");
    assert!(app.current.is_none() && app.restart_blocker().is_some());
    let stop = Arc::new(AtomicBool::new(false));
    let (_tx, rx) = mpsc::channel();
    app.updates.release = update::fixture_release().unwrap();
    app.updates.stage = Stage::Downloading(Transfer {
        job: Job { rx, deadline: None },
        received: Arc::new(AtomicU64::new(100)),
        step: Arc::new(AtomicUsize::new(1)),
        stop: stop.clone(),
    });
    assert_eq!(app.updates.badge(), "下载中 50%");
    click(&mut app, &ctx, "updates");
    assert_eq!(app.update_details().percent, 50);
    click(&mut app, &ctx, "dialog.update_stop");
    assert!(stop.load(Relaxed) && matches!(app.updates.stage, Stage::Available));
    assert!(display(&app).label().contains("仅下载"));
    assert!(app.updates.release.as_mut().unwrap().switch_to_full());
    app.updates.stage = Stage::Failed("安装目录不可写".into());
    assert!(display(&app).find("dialog.update_site").is_some());
    let (tx, rx) = mpsc::channel();
    app.updates.stage = Stage::Installing(Job { rx, deadline: None });
    app.update_action(&ctx, "dialog_cancel");
    assert!(app.has_dialog() && display(&app).find("dialog.cancel").is_none());
    tx.send(Err(anyhow::anyhow!("模拟失败"))).unwrap();
    assert!(!app.updates.poll(&ctx));
    assert_eq!(app.update_details().state, "failed");
    assert!(app.tabs[0].dirty());
}
