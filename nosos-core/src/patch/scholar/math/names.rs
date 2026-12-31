// SPDX-License-Identifier: MPL-2.0
//! The names that LaTeX has for signs, and the signs that Office Math has for
//! them.

/// The sign that a command stands for.
pub(super) fn symbol(command: &str) -> Option<&'static str> {
    Some(match command {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "omicron" => "ο",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "bigvee" => "⋁",
        "bigwedge" => "⋀",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "wp" => "℘",
        "emptyset" | "varnothing" => "∅",
        "angle" => "∠",
        "degree" => "°",
        "triangle" => "△",
        "square" => "□",
        "star" => "⋆",
        "prime" => "′",
        "backslash" => "\\",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "ominus" => "⊖",
        "otimes" => "⊗",
        "odot" => "⊙",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "neg" | "lnot" => "¬",
        "cap" => "∩",
        "cup" => "∪",
        "setminus" => "∖",
        "dagger" => "†",
        "ddagger" => "‡",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "ll" => "≪",
        "gg" => "≫",
        "approx" => "≈",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "equiv" => "≡",
        "propto" => "∝",
        "doteq" => "≐",
        "prec" => "≺",
        "succ" => "≻",
        "perp" => "⊥",
        "parallel" => "∥",
        "mid" => "∣",
        "models" => "⊨",
        "vdash" => "⊢",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "nsubseteq" => "⊈",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "therefore" => "∴",
        "because" => "∵",
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "mapsto" => "↦",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "hookrightarrow" => "↪",
        "rightleftharpoons" => "⇌",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "quad" => "\u{2003}",
        "qquad" => "\u{2003}\u{2003}",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lbrace" => "{",
        "rbrace" => "}",
        "lbrack" => "[",
        "rbrack" => "]",
        "vert" | "lvert" | "rvert" => "|",
        "Vert" | "lVert" | "rVert" => "‖",
        _ => return None,
    })
}

/// Signs for the whole of what comes after them, with bounds.
pub(super) fn large(sign: &str) -> bool {
    matches!(
        sign,
        "∑" | "∏" | "∐" | "∫" | "∬" | "∭" | "∮" | "⋃" | "⋂" | "⋁" | "⋀" | "⨁" | "⨂"
    )
}

/// The marks that go on a letter. The first name of a mark is the one that is
/// written back.
pub(super) const ACCENTS: [(&str, &str); 16] = [
    ("hat", "\u{302}"),
    ("widehat", "\u{302}"),
    ("tilde", "\u{303}"),
    ("widetilde", "\u{303}"),
    ("bar", "\u{305}"),
    ("bar", "\u{304}"),
    ("vec", "\u{20d7}"),
    ("lvec", "\u{20d6}"),
    ("dot", "\u{307}"),
    ("ddot", "\u{308}"),
    ("dddot", "\u{20db}"),
    ("check", "\u{30c}"),
    ("widecheck", "\u{30c}"),
    ("breve", "\u{306}"),
    ("acute", "\u{301}"),
    ("grave", "\u{300}"),
];
pub(super) fn accent(command: &str) -> Option<&'static str> {
    let mut all = ACCENTS.iter();
    all.find(|(name, _)| *name == command)
        .map(|(_, mark)| *mark)
}

/// Words that are functions without a command before them.
pub(super) fn function(word: &str) -> bool {
    matches!(
        word,
        "جا" | "جتا" | "ظا" | "لو" | "نها" | "sin" | "cos" | "tan" | "log" | "ln" | "lim"
    )
}
/// The functions that are commands.
pub(super) fn named(command: &str) -> bool {
    const OTHERS: [&str; 25] = [
        "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh",
        "tanh", "coth", "log", "ln", "lg", "exp", "det", "dim", "ker", "deg", "arg", "gcd", "hom",
        "Pr",
    ];
    command.is_ascii() && (limit(command) || OTHERS.contains(&command))
}
/// The functions with what they go to written below them.
pub(super) fn limit(name: &str) -> bool {
    matches!(
        name,
        "lim" | "limsup" | "liminf" | "max" | "min" | "sup" | "inf" | "argmax" | "argmin" | "نها"
    )
}

/// The letters of the sets of numbers.
pub(super) fn doubled(letter: &str) -> Option<&'static str> {
    Some(match letter {
        "C" => "ℂ",
        "H" => "ℍ",
        "N" => "ℕ",
        "P" => "ℙ",
        "Q" => "ℚ",
        "R" => "ℝ",
        "Z" => "ℤ",
        "E" => "𝔼",
        "1" => "𝟙",
        _ => return None,
    })
}
