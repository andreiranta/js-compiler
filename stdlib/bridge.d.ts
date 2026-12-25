// bridge to c runtime

declare function __rt_array_push(arr: any, value: any): number;
declare function __rt_array_pop(arr: any): any;
declare function __rt_array_shift(arr: any): any;
declare function __rt_string_char_code_at(str: any, index: number): number;
declare function __rt_string_slice(str: any, start: number, end: number): any;
declare function __rt_string_concat(a: any, b: any): any;
declare function __rt_string_from_char_code(code: number): any;
