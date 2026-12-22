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
fn exact_patch_or_installer_only() {
    let v = fixture();
    let current = discover(&v, "0.6.2").unwrap().unwrap();
    assert_eq!(current.notes, "更新说明");
    assert_eq!(current.delta.unwrap().size, 200);
    assert_eq!(current.full_size, Some(2000));
    for older in ["0.6.1", "0.6.0"] {
        assert!(discover(&v, older).unwrap().unwrap().delta.is_none());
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
            discover(&v, "0.6.2").unwrap().unwrap().delta.is_none(),
            "{field}"
        );
    }
    for size in [0, 2000, 630000000] {
        let mut v = fixture();
        v[0]["sizes"]["d.zip"] = json!(size);
        assert!(discover(&v, "0.6.2").unwrap().unwrap().delta.is_none());
    }
}

#[test]
#[ignore = "reads the public Fuyaten catalog and downloads the published signed deltas"]
fn live_catalog() -> anyhow::Result<()> {
    let bytes = fetch().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let base = std::env::var("QB_TEST_BASE")?;
    for (os, arch, target) in [("macos", "aarch64", MAC), ("windows", "x86_64", WIN)] {
        let release = available(&bytes, &base, os, arch).unwrap().unwrap();
        let delta = release.delta.unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let data = transfer::download(&delta, &stop, |_| {})?;
        assert_eq!(archive::digest(&data), delta.sha256);
        let root = std::path::PathBuf::from(std::env::var_os("QB_TEST_ROOT").unwrap());
        for (other_target, other_base) in [
            (
                if target == MAC { WIN } else { MAC },
                version(&base).unwrap(),
            ),
            (target, Version::new(0, 0, 1)),
        ] {
            let mismatch = archive::unpack(
                &data,
                other_target,
                &other_base,
                &release.version,
                &root.join("old").join(os),
                &stop,
            );
            assert!(mismatch.err().unwrap().to_string().contains("系统不匹配"));
        }
        let items = archive::unpack(
            &data,
            target,
            &version(&base).unwrap(),
            &release.version,
            &root.join("old").join(os),
            &stop,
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
            "{os} {base} → {} signed delta {} bytes, {} files match installed application",
            release.version,
            data.len(),
            items.len()
        );
    }
    Ok(())
}
