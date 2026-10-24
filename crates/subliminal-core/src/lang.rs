//! Per-language metadata that syntax definitions don't carry.

/// Comment tokens for a syntax: a line comment, or a block comment's (open, close).
pub fn comment_tokens(syntax: &str) -> Option<(&'static str, Option<&'static str>)> {
    let s = syntax.to_ascii_lowercase();
    let is = |names: &[&str]| names.iter().any(|n| s == *n);
    let has = |names: &[&str]| names.iter().any(|n| s.contains(n));

    if is(&["plain text", "json", "diff"]) {
        None
    } else if has(&["html", "xml", "markdown", "svg", "vue", "svelte"]) {
        Some(("<!--", Some("-->")))
    } else if is(&["css"]) {
        Some(("/*", Some("*/")))
    } else if has(&["ocaml", "f#", "pascal (", "applescript"]) {
        Some(("(*", Some("*)")))
    } else if is(&["r"])
        || has(&[
            "python",
            "ruby",
            "shell",
            "bash",
            "zsh",
            "fish",
            "makefile",
            "perl",
            "yaml",
            "toml",
            "cmake",
            "dockerfile",
            "nix",
            "elixir",
            "julia",
            "powershell",
            "terraform",
            "hcl",
            "nim",
            "crystal",
            "coffeescript",
            "tcl",
            "awk",
            "git",
            "ssh",
            "requirements",
            "dotenv",
            "nginx",
        ])
    {
        Some(("#", None))
    } else if has(&["lua", "sql", "haskell", "elm", "ada", "vhdl"]) {
        Some(("--", None))
    } else if has(&["latex", "tex", "erlang", "matlab", "prolog"]) {
        Some(("%", None))
    } else if has(&["lisp", "clojure", "scheme", "racket", "ini", "assembly", "asm"]) {
        Some((";", None))
    } else if has(&["vim"]) {
        Some(("\"", None))
    } else if has(&["batch"]) {
        Some(("REM", None))
    } else {
        // C family and most modern languages.
        Some(("//", None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_expected_tokens() {
        assert_eq!(comment_tokens("Rust"), Some(("//", None)));
        assert_eq!(comment_tokens("Python"), Some(("#", None)));
        assert_eq!(comment_tokens("Bourne Again Shell (bash)"), Some(("#", None)));
        assert_eq!(comment_tokens("Lua"), Some(("--", None)));
        assert_eq!(comment_tokens("HTML"), Some(("<!--", Some("-->"))));
        assert_eq!(comment_tokens("JSON"), None);
        assert_eq!(comment_tokens("R"), Some(("#", None)));
    }
}
