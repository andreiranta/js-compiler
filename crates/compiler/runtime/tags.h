#ifndef RUNTIME_TAGS_H
#define RUNTIME_TAGS_H

typedef enum {
    PASS_BY_REFERENCE,
    PASS_BY_VALUE
} PassMode;

#define TAG_MASK 0xFF // 8 bits for the tag (type information).
//! we have to use odd numbers because only references are allowed to end with 0
#define TAG_I32       0x01
#define TAG_BOOL      0x03
#define TAG_UNDEFINED 0x05
#define TAG_NULL      0x07

#endif
