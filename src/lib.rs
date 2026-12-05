#![deny(clippy::all)]

#[macro_use]
extern crate napi_derive;

mod case_fold;
mod confusables;
mod parser;
mod text;
mod vm;

use napi::{Error, Result};
use text::Text;
use vm::Program;

/// The thread steps a call may spend by default: about 10–15 ms.
const BUDGET: u32 = 1_000_000;

#[napi(string_enum = "lowercase")]
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
	/// Migrated v6 lists: reproduces v6's `RegexCreator` and `new RegExp(…,
	/// 'gi')`, with content folded by the confusables table and words used as
	/// stored.
	V6,
	/// Lists created in v7: Unicode letters, marks and digits are word units,
	/// and words and content are lower-cased and folded the same way.
	Native,
}

#[napi(string_enum)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WordErrorCode {
	/// The word is empty.
	Empty,
	/// The word is only `*`: v6 compiled it to a pattern matching every
	/// message.
	OnlyWildcards,
	/// The word has a group with a reversed range (`[z-a]`): v6 failed to
	/// compile the whole list.
	ReversedRange,
	/// The word is longer than 32 UTF-16 code units (`native` mode only).
	TooLong,
}

#[napi(string_enum)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WordWarningCode {
	/// The word has 5 or more pieces in a row that overlap each other
	/// (`aaaaa`, `[ab]a[ab]aa`): a repeated letter is already matched by one,
	/// and such words are the slowest to match.
	RepeatedLetters,
}

#[napi(object)]
pub struct CompileOptions {
	pub mode: Mode,
	/// The thread steps `test` and `findAll` may spend per call before they
	/// throw a `BudgetExceeded` error. Defaults to 1,000,000 (about 10–15 ms).
	pub budget: Option<u32>,
}

#[napi(object)]
pub struct WordError {
	/// The index of the word in the compiled list.
	pub index: u32,
	pub word: String,
	pub code: WordErrorCode,
}

#[napi(object)]
pub struct WordWarning {
	/// The index of the word in the compiled list.
	pub index: u32,
	pub word: String,
	pub code: WordWarningCode,
}

#[napi(object)]
pub struct WordMatch {
	/// The UTF-16 offset of the match in the original text.
	pub start: u32,
	/// The UTF-16 offset after the match in the original text.
	pub end: u32,
	/// The index of the matching word in the compiled list.
	pub word_index: u32,
}

#[napi(object, object_from_js = false)]
pub struct CompileResult {
	pub set: WordSet,
	pub errors: Vec<WordError>,
	/// Words compiled into the set that may make it slow.
	pub warnings: Vec<WordWarning>,
}

/// A compiled list of words, matched together in one pass over a text.
#[napi]
pub struct WordSet {
	mode: Mode,
	program: Program,
	size: u32,
	budget: usize,
}

#[napi]
impl WordSet {
	/// Compiles a list of words. A word that cannot be compiled is left out of
	/// the set and reported in `errors`.
	#[napi]
	pub fn compile(words: Vec<String>, options: CompileOptions) -> CompileResult {
		let mut patterns = Vec::new();
		let mut errors = Vec::new();
		let mut warnings = Vec::new();
		for (index, word) in words.into_iter().enumerate() {
			match parser::parse(&word, options.mode) {
				Ok(pattern) => {
					if pattern.repeated_letters() >= 5 {
						warnings.push(WordWarning {
							index: index as u32,
							word,
							code: WordWarningCode::RepeatedLetters,
						});
					}
					patterns.push((index as u32, pattern));
				}
				Err(code) => errors.push(WordError { index: index as u32, word, code }),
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
		let budget = options.budget.unwrap_or(BUDGET) as usize;
		let set = WordSet { mode: options.mode, program: Program::new(options.mode, patterns), size, budget };
		CompileResult { set, errors, warnings }
	}

	/// Whether any word matches the text. Throws a `BudgetExceeded` error if
	/// matching takes more steps than the set's budget.
	#[napi]
	pub fn test(&self, text: String) -> Result<bool, &'static str> {
		let text = Text::new(&text, self.mode);
		let mut steps = self.budget;
		Ok(self.program.find(&text.units, 0, true, &mut steps).map_err(|_| exceeded())?.is_some())
	}

	/// Finds the matches in the text, leftmost first and not overlapping, as
	/// `String.prototype.match` with a global regular expression does. Throws a
	/// `BudgetExceeded` error if matching takes more steps than the set's
	/// budget.
	#[napi]
	pub fn find_all(&self, text: String, limit: Option<u32>) -> Result<Vec<WordMatch>, &'static str> {
		let text = Text::new(&text, self.mode);
		let mut matches = Vec::new();
		let mut from = 0;
		let mut steps = self.budget;
		while matches.len() < limit.unwrap_or(25) as usize {
			let Some(found) = self.program.find(&text.units, from, false, &mut steps).map_err(|_| exceeded())? else {
				break;
			};
			matches.push(WordMatch {
				start: text.starts[found.start],
				end: text.ends[found.end - 1],
				word_index: found.word_index,
			});
			from = found.end;
		}
		Ok(matches)
	}

	/// The number of words in the set.
	#[napi(getter)]
	pub fn size(&self) -> u32 {
		self.size
	}
}

fn exceeded() -> Error<&'static str> {
	Error::new("BudgetExceeded", "Matching ran out of its budget of steps")
}

/// Folds the confusables of a text with the table generated from Unicode's
/// `confusables.txt`, as the `v6` mode does before matching.
#[napi]
pub fn fold_confusables(text: String) -> String {
	text.chars().fold(String::with_capacity(text.len()), |mut output, character| {
		match confusables::fold(character) {
			Some(folded) => output.push_str(folded),
			None => output.push(character),
		}
		output
	})
}
