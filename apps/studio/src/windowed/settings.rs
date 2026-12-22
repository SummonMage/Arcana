//! Arcana's settings window and the headless Mage authoring command.

mod panel;
pub(super) use panel::{SettingsPlugin, SettingsView};

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::author;

pub(super) fn mage_bin() -> Result<OsString, String> {
    let bin = std::env::var_os("ARCANA_MAGE_BIN").unwrap_or_else(|| "mage".into());
    if Path::new(&bin).components().count() > 1 {
        std::path::absolute(&bin)
            .map(|path| path.into_os_string())
            .map_err(|error| error.to_string())
    } else {
        Ok(bin)
    }
}

// Use the same workspace for selection and runs. Studio supplies
// scene context itself and does not load Mage instructions from game projects.
pub(super) fn mage_command(bin: &OsStr) -> Command {
    let mut command = Command::new(bin);
    command.current_dir(std::env::temp_dir());
    command
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Agent {
    Build,
    Plan,
}

#[derive(Deserialize)]
pub(super) struct Selection {
    model: Option<String>,
    agent: Agent,
    effort: String,
}

impl Selection {
    pub(super) fn read(bin: &OsStr) -> Result<Self, String> {
        let mut child = mage_command(bin)
            .arg("selection")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not run Mage: {error}. Check ARCANA_MAGE_BIN."))?;
        let output = author::drain(child.stdout.take().expect("piped stdout"));
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(status)) => {
                    return Err(format!(
                        "Could not load Settings ({status}). Check that ARCANA_MAGE_BIN points to a current Mage build."
                    ));
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                result => {
                    author::reap(&mut child, Duration::ZERO);
                    return Err(match result {
                        Err(error) => format!("Could not read Mage selection: {error}"),
                        _ => "Reading Mage selection timed out.".into(),
                    });
                }
            }
        }
        let bytes = output
            .recv_timeout(Duration::from_millis(250))
            .map_err(|_| "Could not read Mage selection output.")?;
        serde_json::from_slice(&bytes)
            .map_err(|_| "Mage did not return valid Settings. Check ARCANA_MAGE_BIN.".into())
    }

    pub(super) fn is_plan(&self) -> bool {
        self.agent == Agent::Plan
    }

    pub(super) fn configure(&self, command: &mut Command) {
        if let Some(model) = &self.model {
            command.args(["--model", model]);
        }
        command.args([
            "--agent",
            if self.is_plan() { "plan" } else { "build" },
            "--effort",
            &self.effort,
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_subscription_model_and_read_only_defaults_to_run() {
        let selection: Selection =
            serde_json::from_str(r#"{"model":"chatgpt/gpt-5.4","agent":"plan","effort":"high"}"#)
                .unwrap();
        let mut command = Command::new("mage");
        selection.configure(&mut command);
        assert!(selection.is_plan());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "--model",
                "chatgpt/gpt-5.4",
                "--agent",
                "plan",
                "--effort",
                "high"
            ]
            .map(OsStr::new)
        );
    }

    #[test]
    fn cannot_treat_unknown_agent_as_build() {
        assert!(serde_json::from_str::<Selection>(
            r#"{"model":null,"agent":"unknown","effort":"default"}"#
        )
        .is_err());
    }
}
