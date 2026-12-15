//! SteamCMD 输出解析与命令参数的契约测试（ADR 0005 P1）。
//!
//! 不启动真实 steamcmd：解析与参数拼装都是纯函数，落盘用临时目录验证。

use rimsort_integrations::steam::cmd::{DownloadEvent, SteamCmd, SteamCmdConfig, parse_line};
use rimsort_integrations::steam::launch::rungame_uri;

#[test]
fn parses_download_lifecycle() {
    assert_eq!(
        parse_line("Downloading item 2941001234 ..."),
        Some(DownloadEvent::ItemStarted("2941001234".to_string()))
    );
    assert_eq!(
        parse_line("Success. Downloaded item 2941001234 to \"F:\\steamcmd\\content\""),
        Some(DownloadEvent::ItemCompleted("2941001234".to_string()))
    );
    assert_eq!(
        parse_line("ERROR! Download item 2941009999 failed (Failure)."),
        Some(DownloadEvent::ItemFailed("2941009999".to_string()))
    );
    assert_eq!(
        parse_line("ERROR! Not logged on."),
        Some(DownloadEvent::LoginFailed)
    );
    assert!(matches!(
        parse_line("[ 42%] Downloading update (10 of 20)..."),
        Some(DownloadEvent::Stage(_))
    ));
    assert_eq!(
        parse_line("Update state (0x61) downloading, progress: 42.00"),
        None
    );
}

#[test]
fn builds_steamcmd_arguments_like_python_script() {
    let dir = tempfile::tempdir().expect("临时目录");
    let cmd = SteamCmd::new(SteamCmdConfig::new("steamcmd", dir.path()));
    let ids = vec!["111".to_string(), "222".to_string()];
    let args = cmd.command_args(&ids);

    assert_eq!(args.first().map(String::as_str), Some("+force_install_dir"));
    assert!(
        args.windows(2)
            .any(|pair| pair[0] == "+login" && pair[1] == "anonymous")
    );
    let downloads = args
        .windows(4)
        .filter(|window| window[0] == "+workshop_download_item")
        .count();
    assert_eq!(downloads, 2, "每个 pfid 一条下载命令");
    assert!(args.iter().any(|arg| arg == "validate"));
    assert_eq!(args.last().map(String::as_str), Some("+quit"));
}

#[test]
fn launch_uri_carries_app_id_and_optional_args() {
    assert_eq!(rungame_uri(294_100, ""), "steam://rungameid/294100");
    assert_eq!(
        rungame_uri(294_100, "-quicktest"),
        "steam://rungameid/294100//-quicktest"
    );
}
