use std::{fmt::Write as _, fs, path::Path};

fn main() {
	napi_build::setup();
	write_confusables_table();
}

/// Writes the table that ships with the npm package.
fn write_confusables_table() {
	let mut table: Vec<_> = word_match::confusables().collect();
	table.sort_unstable();

	let mut json = format!("{{\n\t\"unicode\": {:?},\n\t\"table\": {{", word_match::UNICODE_VERSION);
	for (index, (source, target)) in table.iter().enumerate() {
		let separator = if index == 0 { "" } else { "," };
		let key: String = source.encode_utf16(&mut [0; 2]).iter().map(|unit| format!("\\u{unit:04x}")).collect();
		write!(json, "{separator}\n\t\t\"{key}\": {target:?}").unwrap();
	}
	json.push_str("\n\t}\n}\n");

	let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../confusables-table.json");
	if fs::read_to_string(&path).ok().as_deref() != Some(json.as_str()) {
		fs::write(path, json).unwrap();
	}
}
