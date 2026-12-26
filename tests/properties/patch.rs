//! Exercise the swap script on inert byte fixtures in a private install root.
//! Nothing in the fixture is executed and no LyX installation is required.
use crate::common::WorkDir;
use proptest::prelude::*;
use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;

fn fixture(tag: u8, bytes: &[u8]) -> Vec<u8> {
    // The script reads a machine field at a fixed offset. Supply only
    // those bytes and leave the rest of the header invalid.
    let mut data = vec![0; 0x40];
    data[0x3c] = 0x40;
    data.extend([b'P', b'E', 0, 0, 0x64, 0x86, tag]);
    data.extend_from_slice(bytes);
    data
}

proptest! {
    #![proptest_config(crate::common::property_cases(3))]

    #[test]
    fn reinstall_and_failed_swaps_always_preserve_the_original_until_restore(
        original in prop::collection::vec(any::<u8>(), 0..64),
        patch in prop::collection::vec(any::<u8>(), 0..64),
        suffix in "[a-zA-Z字]{1,8}",
        missing in any::<bool>(),
    ) {
        let root = WorkDir::new();
        let install = root.path().join(format!("LyX [{suffix}]"));
        let bin = install.join("bin");
        let runtime = root.path().join("runtime");
        fs::create_dir(&install).unwrap();
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&runtime).unwrap();

        // Isolate the mutex and stand in for the Qt DLL version probe.
        // Keep the install, backup, refusal and restore paths unchanged.
        let script = root.path().join("swap.ps1");
        let source = include_str!("../../lyx_patch/swap.ps1")
            .replace(
                r"Global\lq-LyX-patch",
                &format!(r"Local\lq-test-{}", std::process::id()),
            )
            .replace(
                r"[Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $bin 'Qt6Core.dll'))",
                "@{ProductVersion='6.10.2'}",
            );
        fs::write(&script, source).unwrap();
        let run = |action: &str| {
            Command::new("powershell.exe")
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .current_dir(root.path())
                .env_remove("PSModulePath") // Load Windows PowerShell’s own built-in modules.
                .env("LYXDIR", &install)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-ExecutionPolicy",
                    "RemoteSigned",
                    "-File",
                ])
                .arg(&script)
                .args(["-Action", action, "-InstallRoot"])
                .arg(&install)
                .output()
                .unwrap()
        };

        let original = fixture(1, &original);
        let patch = fixture(2, &patch);
        let target = bin.join("LyX.exe");
        let backup = bin.join("LyX.exe.orig");
        let update = runtime.join("LyX2.5.1.exe");
        fs::write(&target, &original).unwrap();
        fs::write(&update, &patch).unwrap();

        for _ in 0..2 {
            let result = run("Install");
            prop_assert!(result.status.success(), "{:?}", result);
            prop_assert_eq!(&fs::read(&target).unwrap(), &patch);
            prop_assert_eq!(&fs::read(&backup).unwrap(), &original);
        }
        fs::write(&update, fixture(3, &patch)).unwrap();
        prop_assert!(!run("Install").status.success());
        prop_assert_eq!(&fs::read(&target).unwrap(), &patch);
        prop_assert_eq!(&fs::read(&backup).unwrap(), &original);
        if missing {
            fs::remove_file(&target).unwrap();
        }
        let result = run("Restore");
        prop_assert!(result.status.success(), "{:?}", result);
        prop_assert!(!backup.exists());
        prop_assert!(!run("Restore").status.success());
        prop_assert_eq!(fs::read(&target).unwrap(), original);
        prop_assert_eq!(fs::read_dir(&bin).unwrap().count(), 1);
    }
}
