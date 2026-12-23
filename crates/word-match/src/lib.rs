//! Matches a list of words against a text in one pass, in linear time.
#![deny(clippy::all)]

mod case_fold;
mod confusables;
mod parser;
mod text;
mod vm;

use std::{error, fmt};

pub use confusables::{confusables, UNICODE_VERSION};
use text::{Offsets, Text};
use vm::Program;

/// The thread steps a call may spend by default: about 10–15 ms.
pub const DEFAULT_BUDGET: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
	/// Migrated v6 lists: reproduces v6's `RegexCreator` and `new RegExp(…,
	/// 'gi')`, with content folded by the confusables table and words used as
	/// stored.
	V6,
	/// Like [`V6`](Self::V6), but the content is matched as it is: for callers
	/// that fold it with a table of their own.
	Folded,
	/// Lists created in v7: Unicode letters, marks and digits are word units,
	/// and words and content are lower-cased and folded the same way.
	Native,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordErrorCode {
	/// The word is empty.
	Empty,
	/// The word is only `*`: v6 compiled it to a pattern matching every
	/// message.
	OnlyWildcards,
	/// The word has a group with a reversed range (`[z-a]`): v6 failed to
	/// compile the whole list.
	ReversedRange,
	/// The word is longer than 32 UTF-16 code units (`Native` mode only).
	TooLong,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordWarningCode {
	/// The word has 5 or more pieces in a row that overlap each other
	/// (`aaaaa`, `[ab]a[ab]aa`): a repeated letter is already matched by one,
	/// and such words are the slowest to match.
	RepeatedLetters,
}

/// A problem with a word of a compiled list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Issue<C> {
	/// The index of the word in the compiled list.
	pub index: u32,
	pub code: C,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WordMatch {
	/// The offset of the match in the original text.
	pub start: u32,
	/// The offset after the match in the original text.
	pub end: u32,
	/// The index of the matching word in the compiled list.
	pub word_index: u32,
}

/// Matching took more steps than the set's budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BudgetExceeded;

impl fmt::Display for BudgetExceeded {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("Matching ran out of its budget of steps")
	}
}

impl error::Error for BudgetExceeded {}

#[derive(Debug)]
pub struct Compiled {
	pub set: WordSet,
	/// Words left out of the set.
	pub errors: Vec<Issue<WordErrorCode>>,
	/// Words compiled into the set that may make it slow.
	pub warnings: Vec<Issue<WordWarningCode>>,
}

/// A compiled list of words, matched together in one pass over a text.
pub struct WordSet {
	mode: Mode,
	program: Program,
	size: u32,
	budget: usize,
}

impl fmt::Debug for WordSet {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.debug_struct("WordSet").field("mode", &self.mode).field("size", &self.size).finish_non_exhaustive()
	}
}

impl WordSet {
	/// Compiles a list of words. A word that cannot be compiled is left out of
	/// the set and reported in `errors`. The budget is the thread steps that
	/// each call may spend, see [`DEFAULT_BUDGET`].
	pub fn compile<I>(words: I, mode: Mode, budget: u32) -> Compiled
	where
		I: IntoIterator,
		I::Item: AsRef<str>,
	{
		let mut patterns = Vec::new();
		let mut errors = Vec::new();
		let mut warnings = Vec::new();
		for (index, word) in (0..).zip(words) {
			match parser::parse(word.as_ref(), mode) {
				Ok(pattern) => {
					if pattern.repeated_letters() >= 5 {
						warnings.push(Issue { index, code: WordWarningCode::RepeatedLetters });
					}
					patterns.push((index, pattern));
				}
				Err(code) => errors.push(Issue { index, code }),
			}
		}

		// v6 joined the words in four alternations, in this order: bounded on
		// both sides, then `*word`, then `word*`, then `*word*`.
		patterns.sort_by_key(|(_, pattern)| match (pattern.left, pattern.right) {
			(true, true) => 0,
			(false, true) => 1,
			(true, false) => 2,
			(false, false) => 3,
		});

		let size = patterns.len() as u32;
		let set = Self { mode, program: Program::new(mode, patterns), size, budget: budget as usize };
		Compiled { set, errors, warnings }
	}

	/// Whether any word matches the text.
	pub fn test(&self, text: &str) -> Result<bool, BudgetExceeded> {
		let text = Text::new(text, self.mode, Offsets::Bytes);
		let mut steps = self.budget;
		Ok(self.program.find(&text.units, 0, true, &mut steps)?.is_some())
	}

	/// Finds the matches in the text, leftmost first and not overlapping, as
	/// `String.prototype.match` with a global regular expression does. The
	/// offsets are in bytes.
	///
	/// A character such as `ﬆ` is matched as several letters. When a match ends
	/// inside of one, the next match starts after it, and is left out if
	/// nothing remains of it.
	pub fn find_all(&self, text: &str, limit: usize) -> Result<Vec<WordMatch>, BudgetExceeded> {
		let mut end = 0;
		self.find(&Text::new(text, self.mode, Offsets::Bytes), limit, |found| {
			found.start = found.start.max(end);
			end = end.max(found.end);
			found.start < found.end
		})
	}

	/// Like [`find_all`](Self::find_all), with offsets in UTF-16 code units, and
	/// with matches that overlap in a character that both have a part of.
	pub fn find_all_utf16(&self, text: &str, limit: usize) -> Result<Vec<WordMatch>, BudgetExceeded> {
		self.find(&Text::new(text, self.mode, Offsets::Utf16), limit, |_| true)
	}

	/// `keep` may change a match, or leave it out, which does not count for the
	/// limit.
	fn find(
		&self,
		text: &Text,
		limit: usize,
		mut keep: impl FnMut(&mut WordMatch) -> bool,
	) -> Result<Vec<WordMatch>, BudgetExceeded> {
		let mut matches = Vec::new();
		let mut from = 0;
		let mut steps = self.budget;
		while matches.len() < limit {
			let Some(found) = self.program.find(&text.units, from, false, &mut steps)? else {
				break;
			};
			let mut kept = WordMatch {
				start: text.starts[found.start],
				end: text.ends[found.end - 1],
				word_index: found.word_index,
			};
			if keep(&mut kept) {
				matches.push(kept);
			}
			from = found.end;
		}
		Ok(matches)
	}

	/// The number of words in the set.
	pub fn size(&self) -> u32 {
		self.size
	}
}

/// Folds the confusables of a text with the table generated from Unicode's
/// `confusables.txt`, as the `V6` mode does before matching.
pub fn fold_confusables(text: &str) -> String {
	text.chars().fold(String::with_capacity(text.len()), |mut output, character| {
		match confusables::fold(character) {
			Some(folded) => output.push_str(folded),
			None => output.push(character),
		}
		output
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn offsets_are_in_bytes_or_in_utf16_units() {
		let set = WordSet::compile(["bad"], Mode::V6, DEFAULT_BUDGET).set;
		let range = |found: Vec<WordMatch>| (found[0].start, found[0].end);
		assert_eq!(range(set.find_all("é 𝐛ad", 25).unwrap()), (3, 9));
		assert_eq!(range(set.find_all_utf16("é 𝐛ad", 25).unwrap()), (2, 6));
	}

	#[test]
	fn folded_leaves_the_text_alone() {
		let find = |mode, text| WordSet::compile(["KoT"], mode, DEFAULT_BUDGET).set.test(text).unwrap();
		assert!(find(Mode::V6, "\u{1d424}ot") && !find(Mode::Folded, "\u{1d424}ot"));
		assert!(find(Mode::Folded, "kOt"));
	}

	#[test]
	fn matches_do_not_share_a_character() {
		let find = |words: &[&str], text, limit| {
			let found = WordSet::compile(words, Mode::V6, DEFAULT_BUDGET).set.find_all(text, limit).unwrap();
			found.into_iter().map(|found| (found.start, found.end, found.word_index)).collect::<Vec<_>>()
		};
		assert_eq!(find(&["*as*", "*tit*"], "aﬆit", 25), [(0, 4, 0), (4, 6, 1)]);
		assert_eq!(find(&["*s*", "*t*"], "ﬆ t", 2), [(0, 3, 0), (4, 5, 1)]);
	}
}
