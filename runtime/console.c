//* for the moment being decided to use C for the implementation, as it doesn't bundle the whole rust std library in the final binary
//* but in the future, when we'll have a lot more functions, we might have to import that anyways so this will be rewritten in Rust
#include <math.h>
#include <stdio.h>
#include <stdint.h>
#include "memory.h"

typedef enum {
    PASS_BY_REFERENCE,
    PASS_BY_VALUE
} PassMode;

#define TAG_MASK 0xFF // 8 bits for the tag (type information).
//! we have to use odd numbers because only references are allowed to end with 0
#define TAG_I32 0x01
#define TAG_BOOL 0x03

void rt_print_f64(double v) {
    if (isnan(v)) {
        printf("NaN\n");
    } else if (isinf(v)) {
        printf(v > 0 ? "Infinity\n" : "-Infinity\n");
    } else if (v == 0.0) {
        printf("0\n");
    } else {
        printf("%.15g\n", v);
    }
}

void rt_console_log(int64_t value) {
    // guard temporary 0 placeholder returned by console.log()
    if (value == 0) {
        puts("undefined"); // undifined like in js
        return;
    }
    //* last bit signifies if we deal with a value or a reference (pointer to the heap)
    //* if it's 1 we have a value (32bit max size), otherwise is 0 (pointers always end with 0 because they are multiple of 8)
    //! rn we only support i32, when we add other tipes, 63bit buffer will decrease so we have more check bits for other types
    int passMode = (value & 1); // LSB
    if (passMode == PASS_BY_VALUE) {
        uint8_t tag = (uint8_t)(value & TAG_MASK);
        switch (tag) {
            case TAG_I32: {
                int32_t num = (int32_t)(value >> 32);
                printf("%d\n", num);
                break;
            }
            case TAG_BOOL: {
                char* boolStr = (value >> 32) ? "true" : "false";
                printf("%s\n", boolStr);
                break;
            }
            default:
                puts("Unknown type tag");
                break;
        }
    } else {
        // asume a string
        ObjHeader *hdr = (ObjHeader *)(uintptr_t)value;
        switch (hdr->type) {
            case OBJ_HEAP_NUMBER: {
                double num = ((ObjHeapNumber *)hdr)->value;
                // this diverges from js standard implementation, as valus such as 0.300..004 are rounded. When switching the runtime to Rust
                // it should hopefully be automatically fixed
                printf("%.15g\n", num);
                break;
            }
            case OBJ_STRING: {
                ObjString *str = (ObjString *)hdr;
                fwrite(str->data, 1, str->length, stdout);
                putchar('\n');
                break;
            }
            default:
                fprintf(stderr, "Unknown object type: %u\n", hdr->type);
                break;
        }
    }
}