//! What the program says of arguments that it cannot use.
use std::process::{Command, Output};

const SECRET: &str = "hunter2secret";

fn run(arguments: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nm-daemon"))
        .args(arguments.split(' '))
        .output()
        .expect("start nm-daemon")
}

/// A password in the wrong place would get into the log of whoever called the program.
#[test]
fn a_refused_argument_is_not_repeated() {
    for (arguments, said) in [
        ("wifi connect a hunter2secret", "unexpected argument found"),
        (
            "wifi connect a --hunter2secret",
            "unexpected argument found",
        ),
        ("hunter2secret", "unrecognized subcommand"),
        ("wifi hunter2secret", "unrecognized subcommand"),
        (
            "wifi connect a --hidden=hunter2secret",
            "unexpected value '…' for '--hidden' found",
        ),
        (
            "wifi connect a --wep-key-type hunter2secret",
            "invalid value '…' for '--wep-key-type <WEP_KEY_TYPE>'\n  [possible values: key, phrase]",
        ),
        // The type of this one quotes what it cannot read in an error of its own.
        (
            "wifi connect a --bssid hunter2secret",
            "invalid value '…' for '--bssid <BSSID>'",
        ),
        (
            "wifi scan --timeout hunter2secret",
            "invalid value '…' for '--timeout <TIMEOUT>'",
        ),
    ] {
        let output = run(arguments);
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(!error.contains(SECRET), "{arguments}: {error}");
        assert!(error.contains(said), "{arguments}: {error}");
        assert!(error.contains("--help"), "{arguments}: {error}");
        assert!(output.stdout.is_empty(), "{arguments}");
        assert_eq!(output.status.code(), Some(2), "{arguments}");
    }
}

/// The names of the program itself are said as before.
#[test]
fn a_refusal_and_the_help_still_name_the_options() {
    for (arguments, said) in [
        (
            "wifi connect a --hiden",
            "a similar argument exists: '--hidden'",
        ),
        ("wifi connect", "<SSID>"),
        (
            "wifi connect a --bssid",
            "a value is required for '--bssid <BSSID>'",
        ),
    ] {
        let output = run(arguments);
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(said), "{arguments}: {error}");
        assert_eq!(output.status.code(), Some(2), "{arguments}");
    }
    let help = run("wifi connect --help");
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--password-stdin")
    );
}
