//! Run the same harness in each checkout. It never starts a window or opens user files.
use super::*;
use crate::shell::Shell;
use std::hint::black_box;
use std::time::Instant;

fn measure(name: &str, batch: u32, mut task: impl FnMut()) {
    for _ in 0..batch {
        task();
    }
    let mut samples = Vec::with_capacity(31);
    for _ in 0..31 {
        let now = Instant::now();
        for _ in 0..batch {
            task()
        }
        samples.push(now.elapsed().as_nanos() / u128::from(batch));
    }
    samples.sort_unstable();
    println!("QB_VM {name} {} {}", samples[15], samples[29]);
}

#[test]
#[ignore = "run with scripts/benchmark_runtime.py"]
fn script_runtime() {
    if std::env::var_os("QB_SCRIPT_BENCH").is_none() {
        return;
    }
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Sheet));
    let mut model = h.app.model(1160, 774);
    measure("first_snapshot", 5, || {
        black_box(Shell::new().unwrap().present(model.clone()).unwrap());
    });
    let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let source = ["workspace.luau", "workspace.lua"]
        .iter()
        .find_map(|file| std::fs::read_to_string(ui.join(file)).ok())
        .unwrap();
    let (mut live, _) = h.shell();
    measure("reload_text", 4, || {
        live.reload(black_box(&source), &model).unwrap();
    });
    let (mut shell, _) = h.shell();
    measure("no_change", 2000, || {
        black_box(shell.present(model.clone()).unwrap());
    });
    measure("status", 100, || {
        let status = model.status.as_mut().unwrap();
        status.zoom = if status.zoom == 110 { 100 } else { 110 };
        black_box(shell.present(model.clone()).unwrap());
    });
    measure("toolbar", 100, || {
        model.finding = !model.finding;
        black_box(shell.present(model.clone()).unwrap());
    });
    measure("menu_event_pair", 50, || {
        shell.context("tab", 1, 1150., 755.).unwrap();
        assert_eq!(shell.click("context.save_as", "").unwrap().1, "1");
    });
    #[cfg(feature = "mcp")]
    measure("analysis_plan", 50, || {
        let query = "local t=qb.read('data',{header=1,columns={'订单号','金额'}})
        return t:filter(col('金额'):gt(0)):group_by('订单号'):agg({n=count(),total=sum('金额')})
                :sort('total','desc'):limit(10)";
        black_box(qingban::analysis::script::compile(query).unwrap());
    });
}
