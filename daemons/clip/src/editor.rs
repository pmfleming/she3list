use std::{ffi::OsStr, io, path::Path};

use tokio::process::Command;

use crate::program;

const INPUT_PLACEHOLDER: &str = "{input}";
const OUTPUT_PLACEHOLDER: &str = "{output}";

/// A shell-free image-editor adapter. The child must block until editing is
/// complete and write a PNG to `{output}`. No output means cancellation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageEditorCommand {
    argv: Vec<String>,
}

impl ImageEditorCommand {
    /// One argument on each line, the program first. No line is empty, as nobody could tell
    /// whether an argument without a letter is meant. Why it is refused is for whoever set it.
    pub fn from_lines(value: &str) -> Result<Self, String> {
        if value.trim_start().starts_with('[') {
            return Err("it is one argument a line now, and no list in brackets".into());
        }
        let argv: Vec<String> = value.lines().map(str::to_owned).collect();
        if argv.is_empty() {
            return Err("it must name a program on its first line".into());
        }
        for (argument, line) in argv.iter().zip(1..) {
            let trimmed = argument.trim();
            if trimmed.is_empty() {
                return Err(format!(
                    "line {line} is empty, and each line is an argument"
                ));
            }
            // Another argument may have them on purpose.
            let literal = line == 1 || [INPUT_PLACEHOLDER, OUTPUT_PLACEHOLDER].contains(&trimmed);
            if literal && trimmed != argument {
                return Err(format!(
                    "line {line} has blanks before or after {trimmed:?}"
                ));
            }
        }
        for required in [INPUT_PLACEHOLDER, OUTPUT_PLACEHOLDER] {
            if !argv.iter().skip(1).any(|argument| argument == required) {
                return Err(format!("no line after the first one is {required}"));
            }
        }
        Ok(Self { argv })
    }

    pub(crate) async fn run(&self, input: &Path, output: &Path) -> io::Result<()> {
        let mut child = self.command(input, output).spawn()?;
        let _process_group = EditorProcessGroup(
            child
                .id()
                .and_then(|id| rustix::process::Pid::from_raw(id as i32)),
        );
        child
            .wait()
            .await?
            .success()
            .then_some(())
            .ok_or_else(|| io::Error::other("Image editor exited unsuccessfully"))
    }

    pub fn command(&self, input: &Path, output: &Path) -> Command {
        let mut command = program::command(&self.argv[0]);
        command.kill_on_drop(true);
        command.process_group(0);
        command.args(
            self.argv[1..]
                .iter()
                .map(|argument| match argument.as_str() {
                    INPUT_PLACEHOLDER => input.as_os_str(),
                    OUTPUT_PLACEHOLDER => output.as_os_str(),
                    _ => OsStr::new(argument),
                }),
        );
        command
    }
}

impl Default for ImageEditorCommand {
    fn default() -> Self {
        Self {
            argv: [
                "satty",
                "--filename",
                INPUT_PLACEHOLDER,
                "--output-filename",
                OUTPUT_PLACEHOLDER,
                "--resize",
                "smart",
                "--early-exit",
                "--actions-on-enter",
                "save-to-file",
                "--actions-on-escape",
                "exit",
                "--actions-on-right-click",
                "save-to-file",
                // Satty's Copy button writes the output but does not race the
                // daemon for ownership of the Wayland clipboard.
                "--save-after-copy",
                "--copy-command",
                "cat >/dev/null",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }
}

struct EditorProcessGroup(Option<rustix::process::Pid>);

impl Drop for EditorProcessGroup {
    fn drop(&mut self) {
        if let Some(process_group) = self.0 {
            let _ =
                rustix::process::kill_process_group(process_group, rustix::process::Signal::KILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ImageEditorCommand;

    #[test]
    fn a_setting_that_is_not_an_argument_a_line_is_refused_by_the_line() {
        for (setting, said) in [
            ("editor\n\n{input}\n{output}", "line 2 is empty"),
            ("editor\n{input}\n{output}\n\n", "line 4 is empty"),
            ("\neditor\n{input}\n{output}", "line 1 is empty"),
            ("editor\n{input}\n{output}\n \t", "line 4 is empty"),
            (" \n{input}\n{output}", "line 1 is empty"),
            ("editor \n{input}\n{output}", "line 1 has blanks"),
            ("\teditor\n{input}\n{output}", "line 1 has blanks"),
            ("editor\n{input} \n{output}", "line 2 has blanks"),
            (
                r#"["editor", "{input}", "{output}"]"#,
                "one argument a line now",
            ),
            (" [\n\"editor\"\n]", "one argument a line now"),
            ("editor\n{output}", "{input}"),
        ] {
            let refused = ImageEditorCommand::from_lines(setting).unwrap_err();
            assert!(refused.contains(said), "{setting:?}: {refused}");
        }
        // The line that the last one ends with is none of its own, and an argument may be
        // anything that says something.
        for setting in [
            "editor\n{input}\n{output}\n",
            "editor\n{input}\n{output}\n-t\n, ",
        ] {
            ImageEditorCommand::from_lines(setting).unwrap();
        }
    }

    #[tokio::test]
    async fn editor_requires_placeholders_and_passes_paths_literally_to_the_process() {
        for invalid in [
            "editor\n{input}",
            "editor\n{output}",
            "editor --in {input} {output}",
            "",
        ] {
            assert!(
                ImageEditorCommand::from_lines(invalid).is_err(),
                "{invalid:?}"
            );
        }
        let directory = tempfile::tempdir().expect("temporary directory");
        let input = directory.path().join("input image; $.png");
        let output = directory.path().join("output image; $.png");
        std::fs::write(&input, b"input").expect("write input");
        let success =
            ImageEditorCommand::from_lines("sh\n-c\ncp \"$1\" \"$2\"\neditor\n{input}\n{output}")
                .expect("success editor");
        success.run(&input, &output).await.expect("editor succeeds");
        assert_eq!(std::fs::read(&output).unwrap(), b"input");
        let failure = ImageEditorCommand::from_lines("sh\n-c\nexit 9\neditor\n{input}\n{output}")
            .expect("failure editor");
        assert!(failure.run(&input, &output).await.is_err());
    }
}
