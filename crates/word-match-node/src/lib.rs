#![deny(clippy::all)]

#[macro_use]
extern crate napi_derive;

use napi::{Error, Result};
use word_match::{BudgetExceeded, DEFAULT_BUDGET};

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

impl From<Mode> for word_match::Mode {
	fn from(mode: Mode) -> Self {
		match mode {
			Mode::V6 => Self::V6,
			Mode::Native => Self::Native,
		}
	}
}

impl From<word_match::WordErrorCode> for WordErrorCode {
	fn from(code: word_match::WordErrorCode) -> Self {
		match code {
			word_match::WordErrorCode::Empty => Self::Empty,
			word_match::WordErrorCode::OnlyWildcards => Self::OnlyWildcards,
			word_match::WordErrorCode::ReversedRange => Self::ReversedRange,
			word_match::WordErrorCode::TooLong => Self::TooLong,
		}
	}
}

impl From<word_match::WordWarningCode> for WordWarningCode {
	fn from(code: word_match::WordWarningCode) -> Self {
		match code {
			word_match::WordWarningCode::RepeatedLetters => Self::RepeatedLetters,
		}
	}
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
	set: word_match::WordSet,
}

#[napi]
impl WordSet {
	/// Compiles a list of words. A word that cannot be compiled is left out of
	/// the set and reported in `errors`.
	#[napi]
	pub fn compile(words: Vec<String>, options: CompileOptions) -> CompileResult {
		let compiled =
			word_match::WordSet::compile(&words, options.mode.into(), options.budget.unwrap_or(DEFAULT_BUDGET));
		let word = |index: u32| words[index as usize].clone();
		CompileResult {
			set: Self { set: compiled.set },
			errors: compiled
				.errors
				.iter()
				.map(|error| WordError { index: error.index, word: word(error.index), code: error.code.into() })
				.collect(),
			warnings: compiled
				.warnings
				.iter()
				.map(|warning| WordWarning {
					index: warning.index,
					word: word(warning.index),
					code: warning.code.into(),
				})
				.collect(),
		}
	}

	/// Whether any word matches the text. Throws a `BudgetExceeded` error if
	/// matching takes more steps than the set's budget.
	#[napi]
	pub fn test(&self, text: String) -> Result<bool, &'static str> {
		self.set.test(&text).map_err(exceeded)
	}

	/// Finds the matches in the text, leftmost first and not overlapping, as
	/// `String.prototype.match` with a global regular expression does. Throws a
	/// `BudgetExceeded` error if matching takes more steps than the set's
	/// budget.
	#[napi]
	pub fn find_all(&self, text: String, limit: Option<u32>) -> Result<Vec<WordMatch>, &'static str> {
		let matches = self.set.find_all_utf16(&text, limit.unwrap_or(25) as usize).map_err(exceeded)?;
		Ok(matches
			.into_iter()
			.map(|found| WordMatch { start: found.start, end: found.end, word_index: found.word_index })
			.collect())
	}

	/// The number of words in the set.
	#[napi(getter)]
	pub fn size(&self) -> u32 {
		self.set.size()
	}
}

fn exceeded(error: BudgetExceeded) -> Error<&'static str> {
	Error::new("BudgetExceeded", error.to_string())
}

/// Folds the confusables of a text with the table generated from Unicode's
/// `confusables.txt`, as the `v6` mode does before matching.
#[napi]
pub fn fold_confusables(text: String) -> String {
	word_match::fold_confusables(&text)
}
