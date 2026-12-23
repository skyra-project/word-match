use crate::{case_fold::canonicalize, confusables, Mode};

/// What the offsets of a [`Text`] count.
#[derive(Clone, Copy, PartialEq)]
pub enum Offsets {
	Bytes,
	Utf16,
}

/// A text normalised for matching: its units, and for each unit the range of
/// the original character it comes from.
pub struct Text {
	pub units: Vec<u32>,
	pub starts: Vec<u32>,
	pub ends: Vec<u32>,
}

impl Text {
	/// `v6`: confusables folded, then UTF-16 code units canonicalised as a
	/// non-Unicode `i` regular expression does. `folded`: the same without
	/// folding. `native`: lower-cased, then
	/// confusables folded, as code points.
	pub fn new(text: &str, mode: Mode, offsets: Offsets) -> Self {
		let mut output = Self { units: Vec::with_capacity(text.len()), starts: Vec::new(), ends: Vec::new() };
		let mut offset = 0u32;
		let fold = |character| if mode == Mode::Folded { None } else { confusables::fold(character) };
		for character in text.chars() {
			let length = match offsets {
				Offsets::Bytes => character.len_utf8(),
				Offsets::Utf16 => character.len_utf16(),
			};
			let end = offset + length as u32;
			match mode {
				Mode::V6 | Mode::Folded if character.is_ascii() => {
					output.push(u32::from(character.to_ascii_uppercase()), offset, end);
				}
				Mode::Native => {
					for lower in character.to_lowercase() {
						match fold(lower) {
							Some(folded) => {
								folded
									.bytes()
									.for_each(|byte| output.push(u32::from(byte.to_ascii_lowercase()), offset, end));
							}
							None => output.push(lower as u32, offset, end),
						}
					}
				}
				Mode::V6 | Mode::Folded => match fold(character) {
					Some(folded) => {
						folded.bytes().for_each(|byte| output.push(canonicalize(u32::from(byte)), offset, end))
					}
					None => {
						for (index, unit) in (offset..).zip(character.encode_utf16(&mut [0; 2]).iter()) {
							let (start, end) = match offsets {
								Offsets::Bytes => (offset, end),
								Offsets::Utf16 => (index, index + 1),
							};
							output.push(canonicalize(u32::from(*unit)), start, end);
						}
					}
				},
			}
			offset = end;
		}
		output
	}

	fn push(&mut self, unit: u32, start: u32, end: u32) {
		self.units.push(unit);
		self.starts.push(start);
		self.ends.push(end);
	}
}

/// Whether a unit is a word character: ASCII `\w` in `v6` mode, a Unicode
/// letter, mark or digit in `native` mode.
pub fn is_word(unit: u32, mode: Mode) -> bool {
	match mode {
		Mode::V6 | Mode::Folded => unit < 0x80 && (unit as u8 == b'_' || (unit as u8).is_ascii_alphanumeric()),
		Mode::Native => char::from_u32(unit).is_some_and(char::is_alphanumeric),
	}
}
