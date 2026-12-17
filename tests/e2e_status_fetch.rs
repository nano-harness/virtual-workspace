use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn run_git(args: &[&str], cwd: &Path) {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap_or_else(|err| panic!("failed to execute git {}: {}", args.join(" "), err));
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_bare_with_commit(root: &Path) -> PathBuf {
    let bare = root.join("origin.git");
    let seed = root.join("seed");
    run_git(
        &[
            "init",
            "--bare",
            "--initial-branch=main",
            bare.to_str().unwrap(),
        ],
        root,
    );
    run_git(
        &["clone", bare.to_str().unwrap(), seed.to_str().unwrap()],
        root,
    );
    run_git(&["checkout", "-B", "main"], &seed);
    run_git(&["config", "user.email", "test@test.com"], &seed);
    run_git(&["config", "user.name", "Test"], &seed);
    fs::write(seed.join("remote.txt"), "remote\n").unwrap();
    run_git(&["add", "-A"], &seed);
    run_git(&["commit", "-m", "init"], &seed);
    run_git(&["push", "-u", "origin", "main"], &seed);
    bare
}

fn vwsd(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vwsd"));
    cmd.env("HOME", home);
    cmd
}

fn status_json(home: &Path) -> (Output, serde_json::Value) {
    let output = vwsd(home)
        .args(["status", "--fetch", "--json"])
        .output()
        .unwrap();
    let report = serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid status JSON: {}; stdout={} stderr={}",
            err,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output, report)
}

#[test]
fn status_fetch_reports_unreachable_origin_and_recovers_after_successful_fetch() {
    let td = TempDir::new().unwrap();
    let home = td.path().join("home");
    let config_dir = home.join(".vws/workspaces");
    fs::create_dir_all(&config_dir).unwrap();
    let origin = init_bare_with_commit(td.path());
    let config = config_dir.join("status.json");
    fs::write(
        &config,
        serde_json::to_vec_pretty(&serde_json::json!({
            "name": "status-fetch",
            "mountpoint": td.path().join("workspace"),
            "sources": [{
                "path": "",
                "mount_as": "repo",
                "remote_git": { "url": origin, "branch": "main" }
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let output = vwsd(&home)
        .args(["mount", "--config", config.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "mount failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let (output, report) = status_json(&home);
    assert!(
        output.status.success(),
        "successful status fetch returned nonzero: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(report["workspaces"][0]["ready"], true);
    assert_eq!(report["workspaces"][0]["sources"][0]["state"], "ready");
    assert_eq!(
        report["workspaces"][0]["sources"][0]["error"],
        serde_json::Value::Null
    );

    let offline = td.path().join("origin.offline");
    fs::rename(&origin, &offline).unwrap();
    let (output, report) = status_json(&home);
    assert!(
        output.status.success(),
        "status reports source errors in JSON and retains zero exit: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(report["workspaces"][0]["ready"], false);
    let source = &report["workspaces"][0]["sources"][0];
    assert_eq!(source["state"], "fetch_error");
    assert!(source["error"]
        .as_str()
        .unwrap()
        .contains("git fetch failed"));

    fs::rename(&offline, &origin).unwrap();
    let (output, report) = status_json(&home);
    assert!(output.status.success());
    assert_eq!(report["workspaces"][0]["ready"], true);
    assert_eq!(report["workspaces"][0]["sources"][0]["state"], "ready");
    assert_eq!(
        report["workspaces"][0]["sources"][0]["error"],
        serde_json::Value::Null
    );
}
