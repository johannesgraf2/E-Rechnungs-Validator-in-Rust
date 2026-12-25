//! Zusätzliche Empfehlung für die Verarbeitung. Das Modell steht in lean/Pruefkern.lean.

/// Wie soll eine Rechnung nach dem vorliegenden Prüfbericht weiterverarbeitet werden?
/// Die Empfehlung setzt voraus, dass die Prüfer das richtige Profil und die richtigen Regeln
/// angewandt haben. Sie ändert weder den Bericht noch die Bewertung des Referenzwerkzeugs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Keine Fehler. Warnungen und Hinweise sind möglich.
    Accept,
    /// Mindestens ein eindeutiger Fehler und kein Grund zur manuellen Prüfung.
    Reject,
    /// Die Befunde erlauben keine automatische Entscheidung.
    Review,
}

pub(crate) enum Finding {
    Message { rule_error: bool, blocking: bool },
    Uncertain,
}

impl Decision {
    fn start(matched: bool) -> Self {
        if matched { Self::Accept } else { Self::Review }
    }

    fn step(self, finding: Finding) -> Self {
        match (self, finding) {
            (Self::Review, _) | (_, Finding::Uncertain) => Self::Review,
            (_, Finding::Message { rule_error: false, blocking: false }) => self,
            (_, Finding::Message { rule_error: true, blocking: true }) => Self::Reject,
            _ => Self::Review,
        }
    }

    pub(crate) fn assess(matched: bool, findings: impl Iterator<Item = Finding>) -> Self {
        findings.fold(Self::start(matched), Self::step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    /// Lean prüft die tatsächlichen Rust-Ergebnisse für beide Startwerte und jeden Übergang.
    /// Der normale Testlauf bleibt ohne Lean und ohne Netz möglich.
    #[test]
    #[ignore = "benötigt Lean 4"]
    fn abgleich_mit_lean() {
        let name = |d| match d {
            Decision::Accept => ".accept",
            Decision::Reject => ".reject",
            Decision::Review => ".review",
        };
        let mut code = String::from(include_str!("../lean/Pruefkern.lean"));
        code.push_str("\nopen Pruefkern\n");
        for matched in [false, true] {
            let result = name(Decision::start(matched));
            writeln!(code, "example : start {matched} = {result} := by decide").unwrap();
        }
        for state in [Decision::Accept, Decision::Reject, Decision::Review] {
            let mut check = |finding, input: &str| {
                let result = name(state.step(finding));
                writeln!(code, "example : step {} ({input}) = {result} := by decide", name(state)).unwrap();
            };
            check(Finding::Uncertain, ".uncertain");
            for rule_error in [false, true] {
                for blocking in [false, true] {
                    check(Finding::Message { rule_error, blocking }, &format!(".message {rule_error} {blocking}"));
                }
            }
        }
        let mut child = Command::new("lean")
            .current_dir("lean")
            .args(["-DwarningAsError=true", "--stdin"])
            .stdin(Stdio::piped())
            .spawn()
            .expect("Lean 4 über Elan installieren");
        child.stdin.take().unwrap().write_all(code.as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());
    }
}
