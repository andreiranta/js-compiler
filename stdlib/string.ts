// @ts-ignore - String is already defined in lib.es2020.d.ts
class String {
    declare readonly length: number;

    charCodeAt(index: number): number {
        return __rt_string_char_code_at(this, index);
    }

    slice(start: number, end: number): string {
        return __rt_string_slice(this, start, end);
    }
}
