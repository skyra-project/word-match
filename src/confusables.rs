include!(concat!(env!("OUT_DIR"), "/confusables.rs"));

/// Returns what a code point folds to, or `None` if it folds to itself.
pub fn fold(character: char) -> Option<&'static str> {
	CONFUSABLES.get(&character).copied()
}
