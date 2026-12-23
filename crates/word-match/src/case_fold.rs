include!(concat!(env!("OUT_DIR"), "/case_fold_v6.rs"));

/// The units whose canonical value differs from themselves, with that value.
pub fn mappings() -> impl Iterator<Item = (u32, u32)> {
	CASE_FOLD_V6.iter().map(|(from, to)| (u32::from(*from), u32::from(*to)))
}

/// ECMAScript `Canonicalize` for a non-Unicode case-insensitive regular
/// expression, as V8 applies it to UTF-16 code units.
pub fn canonicalize(unit: u32) -> u32 {
	match CASE_FOLD_V6.binary_search_by_key(&unit, |(from, _)| u32::from(*from)) {
		Ok(index) => u32::from(CASE_FOLD_V6[index].1),
		Err(_) => unit,
	}
}
