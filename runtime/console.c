//* for the moment being decided to use C for the implementation, as it doesn't bundle the whole rust std library in the final binary
//* but in the future, when we'll have a lot more functions, we might have to import that anyways so this will be rewritten in Rust
#include <stdio.h>
#include <stdint.h>

typedef enum {
    PASS_BY_REFERENCE,
    PASS_BY_VALUE
} PassMode;

void rt_console_log(int64_t value) {
    //* last bit signifies if we deal with a value or a reference (pointer to the heap)
    //* if it's 1 we have a value (63bit max size), otherwise is 0 (pointers always end with 0 because they are multiple of 8)
    //! rn we only support i36, when we add other tipes, 63bit buffer will decrease so we have more check bits for other types
    int passMode = (value & 1); // LSB
    if (passMode == PASS_BY_VALUE) {
        int32_t num = (int32_t)(value >> 1);
        printf("%d\n", num);
    } else {
        puts((char*)value); // asume a string
    }
}