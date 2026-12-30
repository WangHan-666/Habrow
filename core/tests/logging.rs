use browser_core::logging::{Event, Level, kind, line, rotated};

#[test]
fn lines_have_fixed_names_and_fields_only() {
    assert_eq!(line(7, Level::Info, Event::Started), "7\tINFO\tstarted\n");
    assert_eq!(
        line(8, Level::Warn, Event::PermissionAnswered { kind: "camera", allowed: true }),
        "8\tWARN\tpermission_answered\tkind=camera allowed=true\n"
    );
    assert_eq!(
        line(9, Level::Error, Event::FiltersUpdated { ok: 1, total: 2 }),
        "9\tERROR\tfilters_updated\tok=1 total=2\n"
    );
    // Every line is short, single line and free of anything that could carry an address.
    let events = [
        Event::Started,
        Event::WebViewUnavailable,
        Event::PageFailed { recovered: false },
        Event::EngineFailed,
        Event::ProcessFailed,
        Event::PermissionShown,
        Event::ExternalProgramBlocked,
        Event::LocalFileBlocked,
        Event::DownloadDangerous,
        Event::SessionRestored { tabs: 12 },
        Event::SaveFailed { file: "session.txt" },
        Event::DataBusy,
    ];
    for event in events {
        let text = line(u64::MAX, Level::Error, event);
        assert!(
            text.len() < 80 && text.ends_with('\n') && !text[..text.len() - 1].contains('\n'),
            "{text:?}"
        );
    }
}

#[test]
fn io_errors_are_named_by_kind_only() {
    let error = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "C:\\Users\\someone\\secret.txt");
    assert_eq!(kind(&error), "permission_denied");
    assert_eq!(kind(&std::io::Error::other("x")), "other");
}

#[test]
fn long_logs_keep_their_last_whole_lines() {
    let text = "1\n22\n333\n4444\n".repeat(4);
    let kept = rotated(&text, 12);
    assert!(kept.len() <= 12 && kept.starts_with(|c: char| c.is_ascii_digit()), "{kept:?}");
    assert!(text.ends_with(&kept), "the end of the log is what is kept");
    assert_eq!(rotated("short", 100), "short");
    assert_eq!(rotated("a\nb\nc", 0), "");
    // A cut never lands inside a multi-byte character.
    let wide = "é\n".repeat(10);
    let kept = rotated(&wide, 7);
    assert!(wide.ends_with(&kept) && kept.starts_with('é'), "{kept:?}");
}
