//* for the moment being decided to use C for the implementation, as it doesn't bundle the whole rust std library in the final binary
//* but in the future, when we'll have a lot more functions, we might have to import that anyways so this will be rewritten in Rust
#include <math.h>
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include "memory.h"
#include "tags.h"

static void print_utf16(const uint16_t *units, uint32_t length) {
    for (uint32_t i = 0; i < length; i++) {
        uint32_t c = units[i];
        uint8_t buf[4];
        size_t n;

        if (c < 0x80) {
            buf[0] = (uint8_t)c;
            n = 1;
        } else if (c < 0x800) {
            buf[0] = (uint8_t)(0xC0 | (c >> 6));
            buf[1] = (uint8_t)(0x80 | (c & 0x3F));
            n = 2;
        } else if (c >= 0xD800 && c <= 0xDBFF) {
            if (i + 1 < length && units[i + 1] >= 0xDC00 && units[i + 1] <= 0xDFFF) {
                uint32_t low = units[++i];
                uint32_t cp = 0x10000 + (((c - 0xD800) << 10) | (low - 0xDC00));
                buf[0] = (uint8_t)(0xF0 | (cp >> 18));
                buf[1] = (uint8_t)(0x80 | ((cp >> 12) & 0x3F));
                buf[2] = (uint8_t)(0x80 | ((cp >> 6) & 0x3F));
                buf[3] = (uint8_t)(0x80 | (cp & 0x3F));
                n = 4;
            } else {
                // Lone high surrogate -> U+FFFD
                buf[0] = 0xEF; buf[1] = 0xBF; buf[2] = 0xBD;
                n = 3;
            }
        } else if (c >= 0xDC00 && c <= 0xDFFF) {
            // Lone low surrogate -> U+FFFD
            buf[0] = 0xEF; buf[1] = 0xBF; buf[2] = 0xBD;
            n = 3;
        } else {
            buf[0] = (uint8_t)(0xE0 | (c >> 12));
            buf[1] = (uint8_t)(0x80 | ((c >> 6) & 0x3F));
            buf[2] = (uint8_t)(0x80 | (c & 0x3F));
            n = 3;
        }
        fwrite(buf, 1, n, stdout);
    }
}

// Internal writers used by both single- and multi-arg console.log calls.
// These will back the built-in `console.log` function implementation once
// read-only builtin objects and methods are in place.
static void write_f64(double v) {
    if (isnan(v)) {
        fputs("NaN", stdout);
    } else if (isinf(v)) {
        fputs(v > 0 ? "Infinity" : "-Infinity", stdout);
    } else if (v == 0.0) {
        putchar('0');
    } else {
        printf("%.15g", v);
    }
}

static void write_value(int64_t value) {
    // guard temporary 0 placeholder returned by console.log()
    if (value == 0) {
        fprintf(stderr, "Fatal: uninitialized dynamic value\n");
        exit(1);
    }

    int passMode = (value & 1);
    if (passMode == PASS_BY_VALUE) {
        uint8_t tag = (uint8_t)(value & TAG_MASK);
        switch (tag) {
            case TAG_I32: {
                int32_t num = (int32_t)(value >> 32);
                printf("%d", num);
                break;
            }
            case TAG_BOOL: {
                fputs((value >> 32) ? "true" : "false", stdout);
                break;
            }
            case TAG_UNDEFINED:
                fputs("undefined", stdout);
                break;
            case TAG_NULL:
                fputs("null", stdout);
                break;
            default:
                fputs("Unknown type tag", stdout);
                break;
        }
    } else {
        ObjHeader *hdr = (ObjHeader *)(uintptr_t)value;
        switch (hdr->type) {
            case OBJ_HEAP_NUMBER: {
                double num = ((ObjHeapNumber *)hdr)->value;
                // this diverges from js standard implementation, as values such as 0.300..004 are rounded. When switching the runtime to Rust
                // it should hopefully be automatically fixed
                write_f64(num);
                break;
            }
            case OBJ_STRING: {
                ObjString *str = (ObjString *)hdr;
                print_utf16(str->data, str->length);
                break;
            }
            case OBJ_ARRAY: {
                ObjArray *arr = (ObjArray *)hdr;
                putchar('[');
                if (arr->elem_kind == ARR_F64) {
                    double *items = (double *)arr->data;
                    for (uint32_t i = 0; i < arr->length; i++) {
                        if (i > 0) {
                            fputs(", ", stdout);
                        }
                        write_f64(items[i]);
                    }
                } else {
                    int64_t *items = (int64_t *)arr->data;
                    for (uint32_t i = 0; i < arr->length; i++) {
                        if (i > 0) {
                            fputs(", ", stdout);
                        }
                        write_value(items[i]);
                    }
                }
                putchar(']');
                break;
            }
            default:
                fprintf(stderr, "Unknown object type: %u\n", hdr->type);
                break;
        }
    }
}

void rt_print_f64(double v) {
    write_f64(v);
    putchar('\n');
}

void rt_print_f64_sep(double v, int32_t trailing) {
    write_f64(v);
    putchar(trailing);
}

void rt_console_log(int64_t value) {
    write_value(value);
    putchar('\n');
}

void rt_console_log_sep(int64_t value, int32_t trailing) {
    write_value(value);
    putchar(trailing);
}

void rt_print_newline(void) {
    putchar('\n');
}