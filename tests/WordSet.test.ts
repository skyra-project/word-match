import { readFileSync } from 'node:fs';
import { WordSet, foldConfusables } from '../index';

describe('WordSet', () => {
	describe('v6', () => {
		const compile = (...words: string[]) => WordSet.compile(words, { mode: 'v6' });

		test('GIVEN invalid words THEN reports them and compiles the rest', () => {
			const { set, errors } = compile('bad', '', '*', '**', '***', '[z-a]', 'b[a--]', 'good');
			expect(set.size).toBe(2);
			expect(errors).toEqual([
				{ index: 1, word: '', code: 'Empty' },
				{ index: 2, word: '*', code: 'OnlyWildcards' },
				{ index: 3, word: '**', code: 'OnlyWildcards' },
				{ index: 4, word: '***', code: 'OnlyWildcards' },
				{ index: 5, word: '[z-a]', code: 'ReversedRange' },
				{ index: 6, word: 'b[a--]', code: 'ReversedRange' }
			]);
			expect(set.test('good')).toBe(true);
		});

		test('GIVEN a bounded word THEN matches it with repeated letters and gaps', () => {
			const { set } = compile('bad');
			expect(set.test('so BAAAD!')).toBe(true);
			expect(set.test('b.a d')).toBe(true);
			expect(set.test('ébadé')).toBe(false);
			expect(set.test('badly')).toBe(false);
			expect(set.test('b_ad')).toBe(false);
		});

		test('GIVEN wildcards THEN drops the boundary on that side only', () => {
			const { set } = compile('*ass', 'f[uv]ck*');
			expect(set.findAll('grass and fvvck ing')).toEqual([
				{ start: 2, end: 5, wordIndex: 0 },
				{ start: 10, end: 15, wordIndex: 1 }
			]);
			expect(set.test('asses')).toBe(false);
		});

		test('GIVEN symbols and spaces THEN matches them literally', () => {
			const { set } = compile('$hit', 'sh it');
			expect(set.test('$$hit')).toBe(true);
			expect(set.test('sh   it')).toBe(true);
			expect(set.test('shit')).toBe(false);
		});

		test('GIVEN confusables THEN returns offsets into the original text', () => {
			const { set } = compile('bad');
			expect(set.findAll('a 𝐛𝐚𝐝 ﬀ')).toEqual([{ start: 2, end: 8, wordIndex: 0 }]);
			expect(set.findAll('b​ad')).toEqual([{ start: 0, end: 4, wordIndex: 0 }]);
		});

		test('GIVEN overlapping words THEN picks as v6 alternation order did', () => {
			const { set } = compile('*bad*', 'bad');
			expect(set.findAll('bad')).toEqual([{ start: 0, end: 3, wordIndex: 1 }]);
		});

		test('GIVEN a limit THEN stops there', () => {
			const { set } = compile('a');
			expect(set.findAll('a a a a', 2)).toHaveLength(2);
			expect(set.findAll('a '.repeat(30))).toHaveLength(25);
		});
	});

	describe('native', () => {
		const compile = (...words: string[]) => WordSet.compile(words, { mode: 'native' });

		test('GIVEN invalid words THEN reports them and compiles the rest', () => {
			const { set, errors } = compile('bad', '', '**', '́', 'a'.repeat(33), '[z-a]');
			expect(set.size).toBe(1);
			expect(errors.map(({ code }) => code)).toEqual(['Empty', 'OnlyWildcards', 'Empty', 'TooLong', 'ReversedRange']);
		});

		test('GIVEN any letter THEN treats it as part of a word', () => {
			const { set } = compile('bad');
			expect(set.test('あbad')).toBe(false);
			expect(WordSet.compile(['bad'], { mode: 'v6' }).set.test('あbad')).toBe(true);
			expect(set.test('b_ad')).toBe(true);
		});

		test('GIVEN non-Latin words THEN matches them case-insensitively', () => {
			const { set } = compile('кот', 'ΣΟΦΙΑ');
			expect(set.findAll('КОТ к о т σοφια')).toEqual([
				{ start: 0, end: 3, wordIndex: 0 },
				{ start: 4, end: 9, wordIndex: 0 },
				{ start: 10, end: 15, wordIndex: 1 }
			]);
		});

		test('GIVEN a folded word THEN matches folded content', () => {
			const { set } = compile('ＢＡＤ');
			expect(set.findAll('xx 𝐁𝐀𝐃 İ')).toEqual([{ start: 3, end: 9, wordIndex: 0 }]);
		});

		test('GIVEN a space THEN matches any whitespace', () => {
			const { set } = compile('sh it');
			expect(set.test('sh it')).toBe(true);
			expect(set.test('sh\tit')).toBe(true);
			expect(set.test('shit')).toBe(false);
		});
	});

	describe('budget', () => {
		test('GIVEN a text that takes more steps than the budget THEN throws BudgetExceeded', () => {
			const words = Array.from({ length: 50 }, (_, index) => `*${'a'.repeat(20)}${String.fromCharCode(98 + (index % 20))}`);
			const { set } = WordSet.compile(words, { mode: 'v6' });
			for (const call of [() => set.test('a'.repeat(4000)), () => set.findAll('a'.repeat(4000))]) {
				expect(call).toThrowError(expect.objectContaining({ code: 'BudgetExceeded' }));
			}
		});

		test('GIVEN words with repeated letters THEN warns about them and still compiles them', () => {
			const { set, warnings } = WordSet.compile(['loooool', 'lol', '[ab]a[ab]aa', 'baaa'], { mode: 'v6' });
			expect(set.size).toBe(4);
			expect(warnings).toEqual([
				{ index: 0, word: 'loooool', code: 'RepeatedLetters' },
				{ index: 2, word: '[ab]a[ab]aa', code: 'RepeatedLetters' }
			]);
		});

		test('GIVEN a custom budget THEN uses it', () => {
			const { set } = WordSet.compile(['bad'], { mode: 'v6', budget: 1 });
			expect(() => set.test('bbbbbbbbad')).toThrowError(expect.objectContaining({ code: 'BudgetExceeded' }));
			expect(WordSet.compile(['bad'], { mode: 'v6' }).set.test('bbbbbbbbad')).toBe(true);
		});
	});

	describe('foldConfusables', () => {
		test('GIVEN ASCII THEN returns it unchanged', () => {
			const ascii = String.fromCharCode(...Array.from({ length: 128 }, (_, index) => index));
			expect(foldConfusables(ascii)).toBe(ascii);
		});

		test('GIVEN look-alikes THEN folds them to ASCII', () => {
			expect(foldConfusables('ⓑⓐⓓ 𝐛𝐚𝐝 ｂａｄ ﬀ ① é е​ㅤ')).toBe('bad bad bad ff 1 e e');
		});

		test('GIVEN the published table THEN agrees with the addon', () => {
			const { unicode, table } = JSON.parse(readFileSync(new URL('../confusables-table.json', import.meta.url), 'utf8')) as {
				unicode: string;
				table: Record<string, string>;
			};

			expect(unicode).toBe('18.0.0');
			for (const [character, folded] of Object.entries(table)) expect(foldConfusables(character)).toBe(folded);
		});
	});
});
