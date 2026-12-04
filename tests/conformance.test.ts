import { alphabetMap, remove } from 'confusables';
import { WordSet, foldConfusables } from '../index';
import { create, kGroupRangeReplacer, kPatternGroupReplacer } from './v6/RegexCreator';

// The `v6` mode against v6 itself: every word below is compiled with v6's
// `RegexCreator` and `new RegExp(…, 'gi')` (the oracle) and with
// `WordSet.compile(…, { mode: 'v6' })`, then both run on a seeded corpus of
// messages built from the word. The content is folded with word-match's
// confusables table first, so the only difference left to v6 is the table
// itself, listed by the last test.

function random(seed: number) {
	return () => {
		seed = (seed + 0x6d2b79f5) | 0;
		let value = Math.imul(seed ^ (seed >>> 15), 1 | seed);
		value ^= value + Math.imul(value ^ (value >>> 7), 61 | value);
		return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
	};
}

const next = random(0x5eed);
const pick = <T>(values: readonly T[]) => values[Math.floor(next() * values.length)];
const integer = (min: number, max: number) => min + Math.floor(next() * (max - min + 1));

const handWords = [
	'bad',
	'*bad',
	'bad*',
	'*bad*',
	'**bad',
	'bad**',
	'*b*',
	'b*d',
	'f[uv]ck',
	'f[uv]ck*',
	'[a-c]at',
	'[c-c]at',
	'[--]x',
	'[a-]b',
	'[-a]b',
	'[!-/]x',
	'[a-b-z]x',
	'[[a]b',
	'[]a]',
	'[ab',
	'ab]',
	'[]',
	'a[]',
	'x[ab][cd]y',
	'[ab]',
	'[ab]*',
	'$hit',
	'@ss',
	'f.u',
	'a.b',
	'a..b',
	'sh it',
	'a b c',
	'a\nb',
	'a\n',
	'[a\nb]c',
	'x[a-\n]',
	'é',
	'ébad',
	'bañ',
	'кот',
	'😀',
	'a😀b',
	'[😀]x',
	'k',
	'KELVIN',
	'ss',
	'ſ',
	'i',
	'ı',
	'İ',
	'µ',
	'ß',
	'aab',
	'aaa',
	'abab',
	'_a',
	'a_',
	'a_b',
	'\\',
	'a\\b',
	'()',
	'x{2}',
	'^a$',
	'a+b?',
	'|a|',
	'*',
	'**',
	'***',
	'',
	'[z-a]',
	'[a--]',
	'b[z-a]'
];

const alphabet = [
	...'abcdefghijklmnopqrstuvwxyz',
	...'abcdefghijklmnopqrstuvwxyz',
	...'ABCDEFGHIJKLMNOPQRSTUVWXYZ',
	...'0123456789',
	...'_ .$@-[]*\\',
	...'[]*-',
	'é',
	'ñ',
	'к',
	'ſ',
	'K',
	'ß',
	'😀',
	'\n'
];

const randomWords = Array.from({ length: 400 }, () => Array.from({ length: integer(2, 12) }, () => pick(alphabet)).join(''));
const words = [...handWords, ...randomWords];

/** v6 compiled `*` and `**` to `(?:)`, and failed on reversed ranges. */
function oracleRegExp(list: readonly string[]): RegExp | null {
	try {
		return new RegExp(create(list), 'gi');
	} catch {
		return null;
	}
}

function oracle(regExp: RegExp, text: string) {
	const spans: [number, number][] = [];
	regExp.lastIndex = 0;
	let match: RegExpExecArray | null = null;
	while ((match = regExp.exec(text)) !== null) {
		spans.push([match.index, match.index + match[0].length]);
		if (match[0].length === 0) ++regExp.lastIndex;
	}
	return spans;
}

/** The pieces v6 makes of a word: its groups, and every other UTF-16 unit. */
function pieces(word: string): string[][] {
	const body = word.slice(word.startsWith('*') ? 1 : 0, word.length - (word.endsWith('*') && word.length > 1 ? 1 : 0));
	const output: string[][] = [];
	let previous = 0;
	for (const match of body.matchAll(kPatternGroupReplacer)) {
		for (const unit of body.slice(previous, match.index)) output.push([unit]);
		output.push(groupMembers(match[1]));
		previous = match.index + match[0].length;
	}
	for (const unit of body.slice(previous)) output.push([unit]);
	return output;
}

/** Every literal member of a group, each range's endpoints and middle, and the units just outside the range. */
function groupMembers(group: string): string[] {
	const members = new Set<string>();
	let previous = 0;
	for (const match of group.matchAll(kGroupRangeReplacer)) {
		for (const unit of group.slice(previous, match.index)) members.add(unit);
		const [start, end] = [match[1].charCodeAt(0), match[2].charCodeAt(0)];
		for (const unit of [start, end, (start + end) >> 1, start - 1, end + 1]) members.add(String.fromCharCode(unit));
		members.add('-');
		previous = match.index + match[0].length;
	}
	for (const unit of group.slice(previous)) members.add(unit);
	return [...members];
}

const gaps = ['', '', ' ', '.', '_', 'é', '​', '😀', '  ', '-', '\n'];
const neighbours = ['', '', 'a', '7', '_', 'é', '!', ' ', 'к', '😀', 'K'];
const caseSwaps: Record<string, string[]> = { k: ['K', 'K'], s: ['S', 'ſ'], i: ['I', 'ı', 'İ'], ß: ['ẞ', 'SS'], µ: ['μ', 'Μ'] };

function messages(word: string): string[] {
	const parts = pieces(word);
	const output = new Set<string>();
	const base = parts.map((members) => members[0]).join('');
	output.add(base);
	output.add(word);

	// Pieces repeated 1–3 times, every group member, gaps between pieces.
	for (let index = 0; index < 60; ++index) {
		output.add(parts.map((members) => pick(members).repeat(integer(1, 3))).join(pick(gaps)));
		output.add(parts.map((members) => pick(members)).join(''));
	}

	// Case.
	output.add(base.toUpperCase());
	output.add(base.charAt(0).toUpperCase() + base.slice(1));
	for (let index = 0; index < 10; ++index) {
		output.add([...base].map((unit) => (next() < 0.5 ? unit.toUpperCase() : unit.toLowerCase())).join(''));
		output.add([...base].map((unit) => (caseSwaps[unit.toLowerCase()] ? pick(caseSwaps[unit.toLowerCase()]) : unit)).join(''));
	}

	// Confusables, up to 3 substitutions.
	for (let index = 0; index < 20; ++index) {
		const units = [...base];
		for (let count = integer(1, 3); count > 0; --count) {
			const position = integer(0, units.length - 1);
			const alternatives = alphabetMap.get(units[position]) ?? alphabetMap.get(units[position].toUpperCase());
			if (alternatives) units[position] = pick(alternatives);
		}
		output.add(units.join(''));
	}

	// Accents, NFC and NFD, before, inside and after.
	for (let index = 0; index < 10; ++index) {
		const units = [...base];
		const position = integer(0, units.length);
		units.splice(position, 0, pick(['́', 'é', 'é', 'ñ', 'ñ']));
		output.add(units.join(''));
	}

	// Negatives: one piece dropped, two swapped.
	for (let index = 0; index < parts.length; ++index) {
		output.add(
			parts
				.filter((_, other) => other !== index)
				.map((members) => members[0])
				.join('')
		);
		if (index + 1 < parts.length) {
			const swapped = parts.map((members) => members[0]);
			[swapped[index], swapped[index + 1]] = [swapped[index + 1], swapped[index]];
			output.add(swapped.join(''));
		}
	}

	// Neighbours on both sides, and the message inside a sentence.
	const sized = [...output].slice(0, 200);
	for (const message of sized) {
		output.add(`${pick(neighbours)}${message}${pick(neighbours)}`);
		if (next() < 0.25) output.add(`hey ${message} there`);
	}

	return [...output].slice(0, 400);
}

const sentences = Array.from({ length: 2000 }, () =>
	Array.from({ length: integer(1, 12) }, () => pick(randomWords).replaceAll('*', '') + pick(['', ' ', ', ', '. ', '! ', '\n'])).join('')
);

function compare(list: string[], corpus: Iterable<string>) {
	const regExp = oracleRegExp(list)!;
	const { set, errors } = WordSet.compile(list, { mode: 'v6' });
	expect(errors).toEqual([]);

	for (const message of corpus) {
		const folded = foldConfusables(message);
		const expected = oracle(regExp, folded);
		const actual = set.findAll(folded, 1000).map(({ start, end }) => [start, end]);
		expect({ list, message, spans: actual }).toEqual({ list, message, spans: expected });
		expect(set.test(message)).toBe(expected.length !== 0);
	}
}

describe('v6 conformance', () => {
	test('GIVEN each word THEN errors exactly where v6 failed or matched everything', () => {
		for (const [index, word] of words.entries()) {
			const { errors } = WordSet.compile([word], { mode: 'v6' });
			const expected = word === '' ? 'Empty' : /^\*+$/.test(word) ? 'OnlyWildcards' : oracleRegExp([word]) === null ? 'ReversedRange' : null;
			expect({ index, word, code: errors[0]?.code ?? null }).toEqual({ index, word, code: expected });
		}
	});

	test('GIVEN each word alone THEN matches as v6 on its corpus and on the generic sentences', () => {
		for (const word of words) {
			if (word === '' || /^\*+$/.test(word) || oracleRegExp([word]) === null) continue;
			compare([word], [...messages(word), ...sentences.slice(0, 50)]);
		}
	});

	test('GIVEN sets of words THEN matches as v6 with its alternation order', () => {
		const valid = words.filter((word) => word !== '' && !/^\*+$/.test(word) && oracleRegExp([word]) !== null);
		for (let index = 0; index < 40; ++index) {
			const list = Array.from({ length: integer(2, 20) }, () => pick(valid));
			compare(list, [...list.flatMap((word) => messages(word).slice(0, 40)), ...sentences]);
		}
	});

	test('GIVEN the confusables table THEN lists the characters folded differently from v6', async () => {
		const escape = (value: string) =>
			`"${[...value].map((character) => (/^[\x20-\x7e]$/.test(character) ? character : `\\u{${character.codePointAt(0)!.toString(16)}}`)).join('')}"`;

		// npm `remove` leaves text of ASCII letters, digits, whitespace and most
		// punctuation alone; any other character (`$` here) makes it fold ASCII too.
		const lines = ['# code point\tv6 (npm confusables)\tword-match'];
		for (let codePoint = 0; codePoint <= 0x10ffff; ++codePoint) {
			if (codePoint >= 0xd800 && codePoint <= 0xdfff) continue;
			const character = String.fromCodePoint(codePoint);
			const v6 = codePoint < 0x80 ? remove(`$${character}`).slice(1) : remove(character);
			const wordMatch = foldConfusables(character);
			if (v6.toLowerCase() === wordMatch.toLowerCase()) continue;
			lines.push(`U+${codePoint.toString(16).toUpperCase().padStart(4, '0')}\t${escape(v6)}\t${escape(wordMatch)}`);
		}

		await expect([...lines, ''].join('\n')).toMatchFileSnapshot('./confusables-v6-differences.tsv');
	});
});
