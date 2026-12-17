use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn run_git(args: &[&str], cwd: &Path) -> String {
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
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn init_bare_with_commit(bare: &Path, seed: &Path, contents: &str) {
    fs::create_dir_all(bare.parent().unwrap()).unwrap();
    run_git(
        &[
            "init",
            "--bare",
            "--initial-branch=main",
            bare.to_str().unwrap(),
        ],
        bare.parent().unwrap(),
    );
    run_git(
        &["clone", bare.to_str().unwrap(), seed.to_str().unwrap()],
        seed.parent().unwrap(),
    );
    run_git(&["checkout", "-B", "main"], seed);
    run_git(&["config", "user.email", "test@test.com"], seed);
    run_git(&["config", "user.name", "Test"], seed);
    fs::write(seed.join("identity.txt"), contents).unwrap();
    run_git(&["add", "-A"], seed);
    run_git(&["commit", "-m", "init"], seed);
    run_git(&["push", "-u", "origin", "main"], seed);
}

fn vwsd(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vwsd"));
    cmd.env("HOME", home);
    cmd
}

fn run_vwsd(home: &Path, args: &[&str]) {
    let output = vwsd(home).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "vwsd {} failed: stdout={} stderr={}",
        args.join(" "),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_worktree_contents(mountpoint: &Path) {
    assert_eq!(
        fs::read_to_string(mountpoint.join("dotted/identity.txt")).unwrap(),
        "from a.b\n"
    );
    assert_eq!(
        fs::read_to_string(mountpoint.join("nested/identity.txt")).unwrap(),
        "from a/b\n"
    );
}

fn config_json(mountpoint: &Path, dotted: &Path, nested: &Path) -> serde_json::Value {
    serde_json::json!({
        "name": "cache-collisions",
        "mountpoint": mountpoint,
        "sources": [
            {
                "path": "",
                "mount_as": "dotted",
                "remote_git": { "url": dotted, "branch": "main" }
            },
            {
                "path": "",
                "mount_as": "nested",
                "remote_git": { "url": nested, "branch": "main" }
            }
        ]
    })
}

fn cache_paths(home: &Path, url: &Path) -> (PathBuf, PathBuf) {
    let url = url.to_string_lossy();
    (
        vwsd::git_source::shared_bare_path(&url, Some(&home.join(".vws"))).unwrap(),
        vwsd::git_source::isolated_bare_path(&url, "cache-collisions", Some(&home.join(".vws")))
            .unwrap(),
    )
}

#[test]
fn colliding_local_origins_keep_independent_worktrees_across_lifecycles() {
    let td = TempDir::new().unwrap();
    let home = td.path().join("home");
    let config_dir = home.join(".vws/workspaces");
    fs::create_dir_all(&config_dir).unwrap();

    let dotted = td.path().join("a.b");
    let nested = td.path().join("a/b");
    init_bare_with_commit(&dotted, &td.path().join("seed-dotted"), "from a.b\n");
    init_bare_with_commit(&nested, &td.path().join("seed-nested"), "from a/b\n");

    let (dotted_shared, dotted_isolated) = cache_paths(&home, &dotted);
    let (nested_shared, nested_isolated) = cache_paths(&home, &nested);
    assert_ne!(dotted_shared, nested_shared);
    assert_ne!(dotted_isolated, nested_isolated);

    let mountpoint = td.path().join("workspace");
    let config = config_dir.join("cache-collisions.json");
    for _ in 0..2 {
        fs::write(
            &config,
            serde_json::to_vec_pretty(&config_json(&mountpoint, &dotted, &nested)).unwrap(),
        )
        .unwrap();

        for _ in 0..2 {
            run_vwsd(&home, &["mount", "--config", config.to_str().unwrap()]);
            assert_worktree_contents(&mountpoint);
        }
        assert_eq!(
            run_git(&["config", "remote.origin.url"], &dotted_shared),
            dotted.to_string_lossy()
        );
        assert_eq!(
            run_git(&["config", "remote.origin.url"], &nested_shared),
            nested.to_string_lossy()
        );

        for _ in 0..2 {
            run_vwsd(
                &home,
                &["umount", "--config", config.to_str().unwrap(), "--force"],
            );
            assert!(!mountpoint.join("dotted").exists());
            assert!(!mountpoint.join("nested").exists());
        }

        run_vwsd(&home, &["mount", "--config", config.to_str().unwrap()]);
        assert_worktree_contents(&mountpoint);
        run_vwsd(
            &home,
            &["destroy", "--config", config.to_str().unwrap(), "--force"],
        );
        assert!(!config.exists());
        for cache in [
            &dotted_shared,
            &dotted_isolated,
            &nested_shared,
            &nested_isolated,
        ] {
            assert!(
                !cache.exists(),
                "cache was not removed: {}",
                cache.display()
            );
        }
    }
}
