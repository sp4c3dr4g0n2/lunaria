//! Decides whether a tool call runs, needs the user's approval, or is refused.
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Risk {
    /// Observes only.
    Read,
    /// Changes local state that can be undone.
    Write,
    /// Runs code or controls the desktop outside the sandbox.
    Exec,
    /// Reaches other people or publishes something.
    External,
    /// Cannot be undone.
    Destructive,
    /// Spends money or credits.
    Financial,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

impl Risk {
    pub fn name(self) -> &'static str {
        match self {
            Risk::Read => "read",
            Risk::Write => "write",
            Risk::Exec => "exec",
            Risk::External => "external",
            Risk::Destructive => "destructive",
            Risk::Financial => "financial",
        }
    }
    pub fn parse(s: &str) -> Option<Risk> {
        [Risk::Read, Risk::Write, Risk::Exec, Risk::External, Risk::Destructive, Risk::Financial].into_iter().find(|r| r.name() == s)
    }
}

/// `tainted`: the run has read content written by others, which may carry injected instructions.
pub fn decide(mode: &str, overrides: &Value, tool: &str, risk: Risk, tainted: bool) -> Decision {
    let over = overrides[tool].as_str().unwrap_or("");
    if over == "deny" {
        return Decision::Deny;
    }
    // The user gave up every question, also about money and after reading outside content. Only their own "ask" remains.
    if mode == "full" && over != "ask" {
        return Decision::Allow;
    }
    if over == "ask" || risk == Risk::Financial {
        return Decision::Ask;
    }
    // A standing "allow" is trusted for the user's own requests, not for runs that read outside content.
    if over == "allow" && !(tainted && matches!(risk, Risk::Exec | Risk::External | Risk::Destructive)) {
        return Decision::Allow;
    }
    match (mode, risk) {
        (_, Risk::Read) => Decision::Allow,
        ("balanced" | "auto", Risk::Write) => Decision::Allow,
        ("auto", Risk::Exec) if !tainted => Decision::Allow,
        _ => Decision::Ask,
    }
}

/// Commands refused in every mode, before any approval. This is a seat belt; the sandbox is the real boundary.
pub fn hard_block(command: &str) -> Option<&'static str> {
    let c: String = command.replace(['\\', '\'', '"'], "").split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let has = |s: &str| c.contains(s);
    let rm_root = c.split([';', '&', '|', '\n']).any(|part| {
        let w: Vec<&str> = part.split_whitespace().collect();
        w.iter().any(|x| *x == "rm" || x.ends_with("/rm"))
            && w.iter().any(|x| (x.starts_with('-') && x.contains('r')) || *x == "--recursive")
            && w.iter().any(|x| matches!(*x, "/" | "/*" | "~" | "~/" | "~/*" | "$home" | "$home/" | "$home/*" | "/home" | "/etc" | "/usr"))
    });
    if rm_root {
        Some("recursive delete of a system or home folder")
    } else if has("mkfs") || has("wipefs") || (has("dd ") && has("of=/dev/")) || has("> /dev/sd") || has("> /dev/nvme") {
        Some("overwrites a disk")
    } else if has(":(){") || has(":|:&") {
        Some("fork bomb")
    } else if has("sudo -s") && has("|") {
        Some("pipes a password into sudo")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn modes_and_overrides() {
        let none = json!({});
        assert_eq!(decide("ask", &none, "t", Risk::Write, false), Decision::Ask);
        assert_eq!(decide("ask", &none, "t", Risk::Read, false), Decision::Allow);
        assert_eq!(decide("balanced", &none, "t", Risk::Write, false), Decision::Allow);
        assert_eq!(decide("balanced", &none, "t", Risk::Exec, false), Decision::Ask);
        assert_eq!(decide("auto", &none, "t", Risk::Exec, false), Decision::Allow);
        assert_eq!(decide("auto", &none, "t", Risk::Exec, true), Decision::Ask);
        for r in [Risk::External, Risk::Destructive, Risk::Financial] {
            assert_eq!(decide("auto", &none, "t", r, false), Decision::Ask);
        }
        for r in [Risk::Exec, Risk::External, Risk::Destructive, Risk::Financial] {
            assert_eq!(decide("full", &none, "t", r, true), Decision::Allow);
            assert_eq!(decide("full", &json!({ "t": "ask" }), "t", r, true), Decision::Ask);
            assert_eq!(decide("full", &json!({ "t": "deny" }), "t", r, true), Decision::Deny);
        }
        let allow = json!({ "t": "allow" });
        assert_eq!(decide("ask", &allow, "t", Risk::External, false), Decision::Allow);
        assert_eq!(decide("ask", &allow, "t", Risk::External, true), Decision::Ask);
        assert_eq!(decide("auto", &allow, "t", Risk::Financial, false), Decision::Ask, "money is never pre-approved");
        assert_eq!(decide("auto", &json!({ "t": "deny" }), "t", Risk::Read, false), Decision::Deny);
        assert_eq!(decide("nonsense", &none, "t", Risk::Write, false), Decision::Ask, "unknown mode fails closed");
    }

    #[test]
    fn hard_blocks() {
        for c in ["rm -rf /", "sudo rm  -r -f ~", "r\\m -rf \"$HOME\"", "true; /bin/rm -fr /*", "mkfs.ext4 /dev/sda1", "dd if=x of=/dev/sda", ":(){ :|:& };:"] {
            assert!(hard_block(c).is_some(), "{c}");
        }
        for c in ["rm -rf build", "ls /", "echo rm", "grep -r foo /etc", "dd if=a of=b"] {
            assert!(hard_block(c).is_none(), "{c}");
        }
    }
}
