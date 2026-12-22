use std::collections::HashMap;

use crate::{
	parser::{Class, Node, Pattern},
	text::is_word,
	BudgetExceeded, Mode,
};

/// A Pike VM: every word of a set compiled into one program and run as a
/// priority-ordered Thompson NFA simulation. A search is linear in the text
/// length times the program size, and finds the same match as a backtracking
/// engine running the words as one alternation in the same order.
pub struct Program {
	mode: Mode,
	instructions: Vec<Instruction>,
	classes: Vec<Class>,
	/// Where each word starts, in priority order.
	entries: Vec<Entry>,
	/// The words, as indices into `entries`, whose first class contains a unit.
	starts: HashMap<u32, Vec<usize>>,
	/// The words whose first class is too large to index by unit.
	wide: Vec<usize>,
}

enum Instruction {
	/// The previous unit is absent or not a word unit.
	AssertStart,
	/// The next unit is absent or not a word unit.
	AssertEnd,
	Class(usize),
	NonWord,
	Split(usize, usize),
	Jump(usize),
	Match(u32),
}

struct Entry {
	pc: usize,
	/// Whether the word asserts a boundary before it.
	left: bool,
	/// What the unit after the first one must be, when the word has more than
	/// one class: in the first class again, a non-word unit before the second
	/// class, or in the second class.
	follow: Option<Follow>,
}

struct Follow {
	repeat: Option<usize>,
	gap: bool,
	next: usize,
}

pub struct Match {
	pub start: usize,
	pub end: usize,
	pub word_index: u32,
}

impl Program {
	pub fn new(mode: Mode, patterns: Vec<(u32, Pattern)>) -> Self {
		let mut program = Self {
			mode,
			instructions: Vec::new(),
			classes: Vec::new(),
			entries: Vec::new(),
			starts: HashMap::new(),
			wide: Vec::new(),
		};
		for (word_index, pattern) in patterns {
			let entry = program.entries.len();
			match pattern.nodes.first() {
				Some(Node::Plus(class) | Node::One(class)) => match class.units(64) {
					Some(units) => units.for_each(|unit| program.starts.entry(unit).or_default().push(entry)),
					None => program.wide.push(entry),
				},
				_ => program.wide.push(entry),
			}

			let first = program.classes.len();
			let repeat = matches!(pattern.nodes.first(), Some(Node::Plus(_))).then_some(first);
			let follow =
				pattern.nodes.get(1).map(|node| Follow { repeat, gap: matches!(node, Node::Gap), next: first + 1 });
			program.entries.push(Entry { pc: program.instructions.len(), left: pattern.left, follow });
			if pattern.left {
				program.instructions.push(Instruction::AssertStart);
			}

			for node in pattern.nodes {
				let pc = program.instructions.len();
				match node {
					Node::Plus(class) => {
						program.classes.push(class);
						program.instructions.push(Instruction::Class(program.classes.len() - 1));
						program.instructions.push(Instruction::Split(pc, pc + 2));
					}
					Node::One(class) => {
						program.classes.push(class);
						program.instructions.push(Instruction::Class(program.classes.len() - 1));
					}
					Node::Gap => {
						program.instructions.push(Instruction::Split(pc + 1, pc + 3));
						program.instructions.push(Instruction::NonWord);
						program.instructions.push(Instruction::Jump(pc));
					}
				}
			}

			if pattern.right {
				program.instructions.push(Instruction::AssertEnd);
			}
			program.instructions.push(Instruction::Match(word_index));
		}
		program
	}

	/// Finds the leftmost match starting at or after `from`. With `any`, stops
	/// at the first match found, whichever it is. Every thread stepped spends
	/// one of `steps`.
	pub fn find(
		&self,
		units: &[u32],
		from: usize,
		any: bool,
		steps: &mut usize,
	) -> Result<Option<Match>, BudgetExceeded> {
		let mut current = Threads::new(self.instructions.len());
		let mut next = Threads::new(self.instructions.len());
		let mut stack = Vec::new();
		let mut found = None;

		for position in from..=units.len() {
			if found.is_none() {
				let boundary = position == 0 || !is_word(units[position - 1], self.mode);
				let starts = units.get(position).and_then(|unit| self.starts.get(unit)).map_or(&[][..], Vec::as_slice);
				let (mut left, mut right) = (starts.iter().peekable(), self.wide.iter().peekable());
				while let Some(entry) = match (left.peek(), right.peek()) {
					(Some(a), Some(b)) if a < b => left.next(),
					(Some(_), None) => left.next(),
					_ => right.next(),
				} {
					let entry = &self.entries[*entry];
					if (boundary || !entry.left) && self.follows(entry, units.get(position + 1)) {
						self.add(&mut current, &mut stack, entry.pc, position, position, units);
					}
				}
			}

			if current.is_empty() {
				if found.is_some() {
					break;
				}
				continue;
			}

			*steps = steps.checked_sub(current.dense.len()).ok_or(BudgetExceeded)?;

			for &(pc, start) in &current.dense {
				match self.instructions[pc] {
					Instruction::Match(word_index) => {
						found = Some(Match { start, end: position, word_index });
						if any {
							return Ok(found);
						}
						break;
					}
					Instruction::Class(class)
						if units.get(position).is_some_and(|unit| self.classes[class].contains(*unit)) =>
					{
						self.add(&mut next, &mut stack, pc + 1, start, position + 1, units);
					}
					Instruction::NonWord if units.get(position).is_some_and(|unit| !is_word(*unit, self.mode)) => {
						self.add(&mut next, &mut stack, pc + 1, start, position + 1, units);
					}
					_ => {}
				}
			}

			std::mem::swap(&mut current, &mut next);
			next.clear();
		}

		Ok(found)
	}

	fn follows(&self, entry: &Entry, unit: Option<&u32>) -> bool {
		let Some(follow) = &entry.follow else { return true };
		let Some(&unit) = unit else { return false };
		follow.repeat.is_some_and(|class| self.classes[class].contains(unit))
			|| (follow.gap && !is_word(unit, self.mode))
			|| self.classes[follow.next].contains(unit)
	}

	/// Adds the thread at `pc` and every thread reachable from it without
	/// consuming a unit, in priority order.
	fn add(
		&self,
		threads: &mut Threads,
		stack: &mut Vec<usize>,
		pc: usize,
		start: usize,
		position: usize,
		units: &[u32],
	) {
		stack.push(pc);
		while let Some(pc) = stack.pop() {
			if !threads.visit(pc) {
				continue;
			}

			match self.instructions[pc] {
				Instruction::AssertStart => {
					if position == 0 || !is_word(units[position - 1], self.mode) {
						stack.push(pc + 1);
					}
				}
				Instruction::AssertEnd => {
					if units.get(position).is_none_or(|unit| !is_word(*unit, self.mode)) {
						stack.push(pc + 1);
					}
				}
				Instruction::Split(first, second) => {
					stack.push(second);
					stack.push(first);
				}
				Instruction::Jump(target) => stack.push(target),
				Instruction::Class(_) | Instruction::NonWord | Instruction::Match(_) => threads.dense.push((pc, start)),
			}
		}
	}
}

/// The threads at one position: the instructions that consume a unit or
/// match, in priority order, and a generation stamp marking every instruction
/// already visited.
struct Threads {
	dense: Vec<(usize, usize)>,
	visited: Vec<u32>,
	generation: u32,
}

impl Threads {
	fn new(size: usize) -> Self {
		Self { dense: Vec::with_capacity(size), visited: vec![0; size], generation: 1 }
	}

	fn visit(&mut self, pc: usize) -> bool {
		let first = self.visited[pc] != self.generation;
		self.visited[pc] = self.generation;
		first
	}

	fn is_empty(&self) -> bool {
		self.dense.is_empty()
	}

	fn clear(&mut self) {
		self.dense.clear();
		self.generation += 1;
	}
}

#[cfg(test)]
mod tests {
	use crate::{
		parser::parse,
		text::{Offsets, Text},
		vm::Program,
		Mode,
	};

	fn find_all(words: &[&str], text: &str) -> Vec<(usize, usize, u32)> {
		let patterns =
			words.iter().enumerate().map(|(index, word)| (index as u32, parse(word, Mode::V6).unwrap())).collect();
		let program = Program::new(Mode::V6, patterns);
		let text = Text::new(text, Mode::V6, Offsets::Utf16);
		let mut matches = Vec::new();
		let mut from = 0;
		let mut steps = usize::MAX;
		while let Ok(Some(found)) = program.find(&text.units, from, false, &mut steps) {
			matches.push((found.start, found.end, found.word_index));
			from = found.end;
		}
		matches
	}

	#[test]
	fn matches_repeated_units_and_gaps() {
		assert_eq!(find_all(&["bad"], "b..AAa d bad"), vec![(0, 8, 0), (9, 12, 0)]);
	}

	#[test]
	fn backtracks_a_gap_into_a_symbol() {
		assert_eq!(find_all(&["a.b"], "a...b"), vec![(0, 5, 0)]);
		assert_eq!(find_all(&["a.b"], "a b"), vec![]);
	}

	#[test]
	fn prefers_earlier_words_at_the_same_start() {
		assert_eq!(find_all(&["ab*", "abc*"], "abcd"), vec![(0, 2, 0)]);
		assert_eq!(find_all(&["abc*", "ab*"], "abcd"), vec![(0, 3, 0)]);
		assert_eq!(find_all(&["abc", "ab*"], "abcd"), vec![(0, 2, 1)]);
	}

	#[test]
	fn stops_when_the_budget_runs_out() {
		let pattern = parse("*aaaaaaaaab", Mode::V6).unwrap();
		let program = Program::new(Mode::V6, vec![(0, pattern)]);
		let text = Text::new(&"a".repeat(100), Mode::V6, Offsets::Utf16);
		let (mut low, mut high) = (100, 10_000);
		assert!(program.find(&text.units, 0, false, &mut low).is_err());
		assert!(matches!(program.find(&text.units, 0, false, &mut high), Ok(None)));
	}

	#[test]
	fn runs_in_linear_time_on_v6_redos_shapes() {
		let text = "a".repeat(4000) + "!";
		assert_eq!(find_all(&["aaaaaaaaaaaaaaab"], &text), vec![]);
	}
}

#[cfg(test)]
mod parser_tests {
	use crate::{
		parser::{parse, Node},
		Mode, WordErrorCode,
	};

	#[test]
	fn reports_v6_failures() {
		assert_eq!(parse("", Mode::V6).err(), Some(WordErrorCode::Empty));
		assert_eq!(parse("***", Mode::V6).err(), Some(WordErrorCode::OnlyWildcards));
		assert_eq!(parse("[z-a]", Mode::V6).err(), Some(WordErrorCode::ReversedRange));
		assert_eq!(parse("[a--]", Mode::V6).err(), Some(WordErrorCode::ReversedRange));
		assert!(parse("[a-a]", Mode::V6).is_ok());
	}

	#[test]
	fn folds_native_words_and_widens_spaces() {
		assert_eq!(parse(&"a".repeat(33), Mode::Native).err(), Some(WordErrorCode::TooLong));
		let pattern = parse("Ｂ a", Mode::Native).unwrap();
		match &pattern.nodes[..] {
			[Node::Plus(b), Node::Gap, Node::Plus(space), Node::Gap, Node::Plus(_)] => {
				assert!(b.contains('b' as u32));
				assert!(space.contains(0x09) && space.contains(0x3000));
			}
			_ => panic!("unexpected nodes"),
		}
	}

	#[test]
	fn drops_one_boundary_per_asterisk() {
		let pattern = parse("**bad", Mode::V6).unwrap();
		assert!(!pattern.left && pattern.right);
		assert_eq!(pattern.nodes.len(), 7);
	}
}
