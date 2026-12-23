use super::*;
use serde_json::json;

fn fixture() -> serde_json::Value {
    let base = "v0.6.2";
    let latest = "v0.6.3";
    let package = |key: &str, suffix: &str, from: Option<&str>| {
        json!({
            "file":key, "platform":"GPUI macOS", "version":latest, "from":from,
            "channel":CHANNEL, "filename":format!("Qingban-0.6.3-{MAC}-update{suffix}.zip"),
            "sha256":"a".repeat(64),
        })
    };
    json!([{"works":[{"id":"other","version":"99.0.0"},{"id":"qingban","version":latest,
        "releaseNotes":"更新说明\n\nSHA-256\n...","history":[{"version":"10.0.0"}],"downloads":[
        package("a.zip","",None), package("d.zip","-from-0.6.2",Some(base)),
        {"version":latest,"platform":"macOS","file":"i.dmg","filename":"Qingban-0.6.3-macOS-arm64.dmg"},
        {"version":"v0.5.0","platform":"macOS","file":"e.zip","filename":"Qingban-0.5.0-macos-arm64-notarized-update.zip"}
    ]}],"sizes":{"a.zip":2000,"d.zip":200,"i.dmg":2050}}])
}

fn discover(v: &serde_json::Value, current: &str) -> Check {
    available(&serde_json::to_vec(v).unwrap(), current, "macos", "aarch64")
}

pub(crate) fn fixture_release() -> Check {
    discover(&fixture(), "0.6.2")
}

#[test]
fn exact_patch_or_full_package() {
    let v = fixture();
    let current = discover(&v, "0.6.2").unwrap().unwrap();
    assert_eq!(current.notes, "更新说明");
    assert_eq!(current.deltas.len(), 1);
    assert_eq!(current.size(), 200);
    assert_eq!(current.full.unwrap().size, 2000);
    for older in ["0.6.1", "0.6.0"] {
        let r = discover(&v, older).unwrap().unwrap();
        assert!(r.deltas.is_empty());
        assert_eq!(r.size(), 2000);
    }
    for up_to_date in ["0.6.3", "0.6.10", "1.0.0"] {
        assert!(discover(&v, up_to_date).unwrap().is_none());
    }
    for (os, arch) in [
        ("macos", "x86_64"),
        ("windows", "x86_64"),
        ("windows", "aarch64"),
    ] {
        assert!(
            available(&serde_json::to_vec(&v).unwrap(), "0.6.2", os, arch)
                .unwrap()
                .is_none()
        );
    }
    let mut invalid = v.clone();
    invalid[0]["works"][1]["version"] = json!("v0.7.0-rc.1");
    assert_eq!(discover(&invalid, "0.6.2"), Ok(None));
    assert_eq!(discover(&json!([]), "0.6.2"), Err(Error::Catalog));
}

#[test]
fn ignore_other_channels_bases_and_untrusted_object_names() {
    for (field, value) in [
        ("platform", "macOS"),
        ("channel", ""),
        ("from", "0.6.1"),
        ("filename", "update.zip"),
        ("file", "../d.zip"),
        ("file", "https://example.test/other.zip"),
        ("sha256", ""),
        ("version", "v0.5.0"),
    ] {
        let mut v = fixture();
        v[0]["works"][1]["downloads"][1][field] = json!(value);
        assert!(
            discover(&v, "0.6.2").unwrap().unwrap().deltas.is_empty(),
            "{field}"
        );
    }
    for size in [0, 2000, 630000000] {
        let mut v = fixture();
        v[0]["sizes"]["d.zip"] = json!(size);
        assert!(discover(&v, "0.6.2").unwrap().unwrap().deltas.is_empty());
    }
}

#[test]
fn smallest_route_may_skip_releases_and_beat_a_direct_download() {
    let mut v = fixture();
    let mut sizes = json!({});
    let mut row = |to: u8, entries: &[(u8, u64)]| {
        let downloads = entries.iter().map(|&(base, size)| {
            let key = format!("{base}-{to}.zip");
            sizes[&key] = json!(size * 1_000_000);
            let suffix = if base == 0 { String::new() } else { format!("-from-0.6.{base}") };
            json!({
                "file":key, "platform":"GPUI macOS", "version":format!("v0.6.{to}"),
                "from":(base > 0).then(|| format!("v0.6.{base}")), "channel":CHANNEL,
                "filename":format!("Qingban-0.6.{to}-{MAC}-update{suffix}.zip"),"sha256":"b".repeat(64),
            })
        }).collect::<Vec<_>>();
        json!({"version":format!("v0.6.{to}"), "isPublic":true,"downloads":downloads})
    };
    let mut work = row(9, &[(0, 15), (4, 8), (7, 3), (8, 2)]);
    work["id"] = json!("qingban");
    work["history"] = json!([
        row(8, &[(7, 1)]),
        row(7, &[(4, 2), (6, 1)]),
        row(6, &[(5, 2)]),
        row(5, &[(4, 1)])
    ]);
    v[0]["works"][1] = work;
    v[0]["sizes"] = sizes;
    let plan = |v: &serde_json::Value| discover(v, "0.6.4").unwrap().unwrap();
    let mut route = plan(&v);
    assert_eq!(route.size(), 5_000_000);
    assert_eq!(
        route.deltas.iter().map(|d| d.to.patch).collect::<Vec<_>>(),
        [7, 9]
    );
    assert!(route.switch_to_full());
    assert_eq!(route.size(), 15_000_000);
    assert!(!route.switch_to_full());
    v[0]["sizes"]["4-9.zip"] = json!(5_000_000);
    assert_eq!(plan(&v).deltas.len(), 1);
    v[0]["sizes"]["0-9.zip"] = json!(5_000_000);
    assert!(plan(&v).deltas.is_empty());
    v[0]["sizes"]["4-9.zip"] = json!(8_000_000);
    v[0]["sizes"]["0-9.zip"] = json!(15_000_000);
    v[0]["works"][1]["history"][1]["isPublic"] = json!(false);
    assert_eq!(plan(&v).size(), 8_000_000);
    let direct = v[0]["works"][1]["downloads"][1].clone();
    v[0]["works"][1]["downloads"]
        .as_array_mut()
        .unwrap()
        .push(direct);
    assert!(plan(&v).deltas.is_empty());
}

#[test]
#[ignore = "reads the public Fuyaten catalog and downloads the selected signed updates"]
fn live_catalog() -> anyhow::Result<()> {
    // A frozen copy of the public metadata can exercise an older route after
    // a backfill. All downloads still use the production origin and keys.
    let bytes = if let Some(path) = std::env::var_os("QB_TEST_CATALOG") {
        std::fs::read(path)?
    } else {
        fetch().map_err(|e| anyhow::anyhow!("{e:?}"))?
    };
    let base = std::env::var("QB_TEST_BASE")?;
    let root = std::path::PathBuf::from(std::env::var_os("QB_TEST_ROOT").unwrap());
    let current = version(&base).unwrap();
    for (os, arch, target) in [("macos", "aarch64", MAC), ("windows", "x86_64", WIN)] {
        let release = available(&bytes, &base, os, arch).unwrap().unwrap();
        if let Ok(expected) = std::env::var("QB_TEST_STEPS") {
            assert_eq!(release.deltas.len(), expected.parse::<usize>()?);
        }
        let stop = std::sync::atomic::AtomicBool::new(false);
        let packages = transfer::collect(&release, &stop, |_, _| {})?;
        let original = root.join("old").join(os);
        let other = if target == MAC { WIN } else { MAC };
        let first = &packages[0];
        let mismatch = archive::unpack(
            &first.bytes,
            archive::Expected {
                target: other,
                from: first.from,
                to: first.to,
                prior_digest: None,
            },
            &original,
            &stop,
        );
        assert!(mismatch.err().unwrap().to_string().contains("系统不匹配"));
        let items = install::reconstruct(
            &original,
            target,
            &current,
            &release.version,
            packages,
            &stop,
            |_| {},
        )?;
        for item in &items {
            assert_eq!(
                archive::installed(&root.join("new").join(os), item.name, item.link)?,
                item.data,
                "{}",
                item.name
            );
        }
        println!(
            "{os} {base} → {} signed update {} bytes, {} files match installed application",
            release.version,
            release.size(),
            items.len()
        );
    }
    Ok(())
}
