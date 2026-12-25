//! Die eingebauten Funktionen, die in den Regeldateien vorkommen.
//!
//! Eine unbekannte Funktion ist schon beim Laden der Regeln ein Fehler, nicht erst bei der Prüfung.

use super::ast::Atomic;

macro_rules! functions {
    ($($variant:ident $name:literal $min:literal ..= $max:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Func {
            $($variant,)*
            /// Konstruktor wie `xs:decimal(…)`.
            Cast(Atomic),
        }

        /// Funktion zu Name (ohne Präfix) und Zahl der Argumente im Namensraum `fn`.
        pub fn lookup(name: &str, arity: usize) -> Option<Func> {
            match name {
                $($name if ($min..=$max).contains(&arity) => Some(Func::$variant),)*
                _ => None,
            }
        }
    };
}

functions! {
    Abs "abs" 1..=1;
    Boolean "boolean" 1..=1;
    Ceiling "ceiling" 1..=1;
    CodepointsToString "codepoints-to-string" 1..=1;
    Concat "concat" 2..=usize::MAX;
    Contains "contains" 2..=2;
    Count "count" 1..=1;
    Current "current" 0..=0;
    DistinctValues "distinct-values" 1..=1;
    Document "document" 1..=1;
    Empty "empty" 1..=1;
    EndsWith "ends-with" 2..=2;
    Exists "exists" 1..=1;
    False "false" 0..=0;
    Floor "floor" 1..=1;
    IndexOf "index-of" 2..=2;
    Last "last" 0..=0;
    LocalName "local-name" 0..=1;
    LowerCase "lower-case" 1..=1;
    Matches "matches" 2..=3;
    Max "max" 1..=1;
    Min "min" 1..=1;
    Name "name" 0..=1;
    NamespaceUri "namespace-uri" 0..=1;
    NormalizeSpace "normalize-space" 0..=1;
    Not "not" 1..=1;
    Number "number" 0..=1;
    Position "position" 0..=0;
    Replace "replace" 3..=4;
    Reverse "reverse" 1..=1;
    Root "root" 0..=1;
    Round "round" 1..=1;
    StartsWith "starts-with" 2..=2;
    String "string" 0..=1;
    StringJoin "string-join" 2..=2;
    StringLength "string-length" 0..=1;
    StringToCodepoints "string-to-codepoints" 1..=1;
    Substring "substring" 2..=3;
    SubstringAfter "substring-after" 2..=2;
    SubstringBefore "substring-before" 2..=2;
    Sum "sum" 1..=2;
    Tokenize "tokenize" 2..=3;
    Translate "translate" 3..=3;
    True "true" 0..=0;
    UpperCase "upper-case" 1..=1;
}

/// Atomarer Typ zu einem Namen im Namensraum von XML Schema.
pub fn atomic(name: &str) -> Option<Atomic> {
    Some(match name {
        "string" => Atomic::String,
        "untypedAtomic" => Atomic::Untyped,
        "anyAtomicType" => Atomic::Any,
        "boolean" => Atomic::Boolean,
        "integer" => Atomic::Integer,
        "decimal" => Atomic::Decimal,
        "double" => Atomic::Double,
        "date" => Atomic::Date,
        "anyURI" => Atomic::AnyUri,
        _ => return None,
    })
}

impl Func {
    /// Liefert die Funktion immer einen Wahrheitswert? Dann hängt ein Prädikat damit nicht von
    /// der Stelle in der Folge ab.
    pub fn returns_boolean(self) -> bool {
        matches!(
            self,
            Func::Boolean
                | Func::Contains
                | Func::Empty
                | Func::EndsWith
                | Func::Exists
                | Func::False
                | Func::Matches
                | Func::Not
                | Func::StartsWith
                | Func::True
                | Func::Cast(Atomic::Boolean)
        )
    }

    /// Liefert die Funktion immer Text? Auch dann zählt im Prädikat nur der Wahrheitswert.
    pub fn returns_string(self) -> bool {
        matches!(
            self,
            Func::Concat
                | Func::LocalName
                | Func::LowerCase
                | Func::Name
                | Func::NamespaceUri
                | Func::NormalizeSpace
                | Func::Replace
                | Func::String
                | Func::StringJoin
                | Func::Substring
                | Func::SubstringAfter
                | Func::SubstringBefore
                | Func::Translate
                | Func::UpperCase
        )
    }
}
