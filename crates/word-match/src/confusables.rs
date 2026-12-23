include!(concat!(env!("OUT_DIR"), "/confusables.rs"));

/// Returns what a code point folds to, or `None` if it folds to itself.
pub fn fold(character: char) -> Option<&'static str> {
	CONFUSABLES.get(&character).copied()
}

/// Every character of the table, with what it folds to, in no particular order.
pub fn confusables() -> impl Iterator<Item = (char, &'static str)> {
	CONFUSABLES.entries().map(|(source, target)| (*source, *target))
}
