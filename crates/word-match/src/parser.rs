use crate::{
	case_fold,
	text::{Offsets, Text},
	Mode, WordErrorCode,
};

const ASTERISK: u32 = '*' as u32;
const GROUP_START: u32 = '[' as u32;
const GROUP_END: u32 = ']' as u32;
const HYPHEN: u32 = '-' as u32;

/// A word compiled to the shape of v6's `RegexCreator` output: boundary
/// assertions around a sequence of nodes.
pub struct Pattern {
	/// `(?<=^|\W)` before the word: it did not start with `*`.
	pub left: bool,
	/// `(?=$|\W)` after the word: it did not end with `*`.
	pub right: bool,
	pub nodes: Vec<Node>,
}

impl Pattern {
	/// The most pieces in a row that overlap each other: on a run of a unit
	/// they share, every one of them stays alive.
	pub fn repeated_letters(&self) -> usize {
		let mut longest = 0;
		let mut run: Vec<&Class> = Vec::new();
		for class in self.nodes.iter().filter_map(|node| match node {
			Node::Plus(class) | Node::One(class) => Some(class),
			Node::Gap => None,
		}) {
			if !run.iter().all(|other| other.intersects(class)) {
				run.clear();
			}
			run.push(class);
			longest = longest.max(run.len());
		}
		longest
	}
}

pub enum Node {
	/// One or more units of the class (`x+`, `[…]+`).
	Plus(Class),
	/// Exactly one unit of the class (a line terminator v6 copied verbatim).
	One(Class),
	/// Zero or more non-word units (`\W*`).
	Gap,
}

/// A set of units, as sorted and disjoint inclusive ranges.
pub struct Class(Vec<(u32, u32)>);

impl Class {
	fn new(mut ranges: Vec<(u32, u32)>) -> Self {
		ranges.sort_unstable();

		let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
		for (start, end) in ranges {
			match merged.last_mut() {
				Some((_, last)) if start <= *last + 1 => *last = (*last).max(end),
				_ => merged.push((start, end)),
			}
		}
		Self(merged)
	}

	/// The units of the class, if there are at most `limit` of them.
	pub fn units(&self, limit: u32) -> Option<impl Iterator<Item = u32> + '_> {
		let size: u32 = self.0.iter().map(|(start, end)| end - start + 1).sum();
		(size <= limit).then(|| self.0.iter().flat_map(|(start, end)| *start..=*end))
	}

	fn intersects(&self, other: &Class) -> bool {
		self.0.iter().any(|(start, end)| other.0.iter().any(|(low, high)| start <= high && low <= end))
	}

	pub fn contains(&self, unit: u32) -> bool {
		self.0
			.binary_search_by(|(start, end)| {
				if *end < unit {
					std::cmp::Ordering::Less
				} else if *start > unit {
					std::cmp::Ordering::Greater
				} else {
					std::cmp::Ordering::Equal
				}
			})
			.is_ok()
	}
}

pub fn parse(word: &str, mode: Mode) -> Result<Pattern, WordErrorCode> {
	let units: Vec<u32> = match mode {
		Mode::V6 | Mode::Folded => word.encode_utf16().map(u32::from).collect(),
		Mode::Native if word.encode_utf16().count() > 32 => return Err(WordErrorCode::TooLong),
		Mode::Native => Text::new(word, mode, Offsets::Bytes).units,
	};

	if units.is_empty() {
		return Err(WordErrorCode::Empty);
	}
	if units.iter().all(|unit| *unit == ASTERISK) {
		return Err(WordErrorCode::OnlyWildcards);
	}

	// `processWordBoundaries`: one `*` on each side drops that boundary.
	let left = units[0] != ASTERISK;
	let right = units[units.len() - 1] != ASTERISK;
	let body = &units[usize::from(!left)..units.len() - usize::from(!right)];

	let mut parser = Parser { mode, nodes: Vec::new() };
	parser.body(body)?;
	Ok(Pattern { left, right, nodes: parser.nodes })
}

struct Parser {
	mode: Mode,
	nodes: Vec<Node>,
}

impl Parser {
	/// `processWordPatternsWithGroups`: groups are `\[([^\]]+)\]`, the text
	/// around them is processed letter by letter, joined by gaps.
	fn body(&mut self, body: &[u32]) -> Result<(), WordErrorCode> {
		let mut previous = 0;
		let mut index = 0;
		while index < body.len() {
			let end = (body[index] == GROUP_START)
				.then(|| body[index + 1..].iter().position(|unit| *unit == GROUP_END))
				.flatten()
				.map(|position| index + 1 + position);

			match end {
				Some(end) if end > index + 1 => {
					if previous < index {
						self.letters(&body[previous..index]);
						self.nodes.push(Node::Gap);
					}

					let class = self.group(&body[index + 1..end])?;
					self.nodes.push(Node::Plus(class));
					if body.get(end + 1).is_some_and(|unit| self.continues(*unit)) {
						self.nodes.push(Node::Gap);
					}

					previous = end + 1;
					index = end + 1;
				}
				_ => index += 1,
			}
		}

		if previous < body.len() {
			self.letters(&body[previous..]);
		}
		Ok(())
	}

	/// `processWordPattern`: `x+` per unit with a gap before the next one;
	/// line terminators are not matched by `.` and are copied verbatim.
	fn letters(&mut self, letters: &[u32]) {
		for (index, unit) in letters.iter().enumerate() {
			if !self.continues(*unit) {
				self.nodes.push(Node::One(self.letter(*unit)));
				continue;
			}

			self.nodes.push(Node::Plus(self.letter(*unit)));
			if letters.get(index + 1).is_some_and(|unit| self.continues(*unit)) {
				self.nodes.push(Node::Gap);
			}
		}
	}

	/// `processGroup`: `(.)-(.)` is a range, `x-x` is `x` and `-`, and every
	/// other unit is literal.
	fn group(&self, group: &[u32]) -> Result<Class, WordErrorCode> {
		let mut ranges = Vec::new();
		let mut index = 0;
		while index < group.len() {
			match group.get(index..index + 3) {
				Some(&[start, HYPHEN, end]) if self.continues(start) && self.continues(end) => {
					if start == end {
						ranges.extend([(start, start), (HYPHEN, HYPHEN)]);
					} else if start > end {
						return Err(WordErrorCode::ReversedRange);
					} else {
						ranges.push((start, end));
					}
					index += 3;
				}
				_ => {
					ranges.push((group[index], group[index]));
					index += 1;
				}
			}
		}
		Ok(self.class(ranges))
	}

	/// Whether `.` matches the unit, so v6 gave it `+` and a following gap.
	fn continues(&self, unit: u32) -> bool {
		match self.mode {
			Mode::V6 | Mode::Folded => !matches!(unit, 0x0A | 0x0D | 0x2028 | 0x2029),
			Mode::Native => true,
		}
	}

	/// The class of units the ranges match: in `v6` mode, case-insensitively,
	/// by their canonical values (the text is canonicalised, so the units that
	/// are not canonical never meet the class); in `native` mode, as folded.
	fn class(&self, ranges: impl IntoIterator<Item = (u32, u32)>) -> Class {
		let mut ranges: Vec<(u32, u32)> = ranges.into_iter().collect();
		if self.mode != Mode::Native {
			let (one, many): (Vec<_>, Vec<_>) = ranges.iter().copied().partition(|(start, end)| start == end);
			let mut canonical: Vec<_> = one.into_iter().map(|(unit, _)| case_fold::canonicalize(unit)).collect();
			if !many.is_empty() {
				let is_in = |unit: u32| many.iter().any(|(start, end)| (*start..=*end).contains(&unit));
				canonical.extend(case_fold::mappings().filter(|(from, _)| is_in(*from)).map(|(_, to)| to));
			}
			let canonical = canonical.into_iter().map(|unit| (unit, unit));
			ranges.extend(canonical);
		}
		Class::new(ranges)
	}

	/// The class of a letter: in `native` mode, any whitespace matches a space.
	fn letter(&self, unit: u32) -> Class {
		match self.mode {
			Mode::Native if char::from_u32(unit).is_some_and(char::is_whitespace) => Class::new(
				(0..=0x3000)
					.filter(|unit| char::from_u32(*unit).is_some_and(char::is_whitespace))
					.map(|unit| (unit, unit))
					.collect(),
			),
			_ => self.class([(unit, unit)]),
		}
	}
}
