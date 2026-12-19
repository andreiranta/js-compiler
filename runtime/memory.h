#ifndef RUNTIME_MEMORY_H
#define RUNTIME_MEMORY_H

#include <stdint.h>

#include "tags.h"

#define STATIC_REFCOUNT UINT32_MAX

// stuff defined on the heap
typedef enum {
    OBJ_HEAP_NUMBER = 1,
    OBJ_STRING = 2,
    OBJ_ARRAY  = 3,
} ObjType;

typedef struct {
    uint32_t refcount; // STATIC_REFCOUNT for immortal .rodata literals
    uint32_t type;     // ObjType
} ObjHeader;

// memory definitions

// string
typedef struct {
    ObjHeader header;
    uint32_t length;   // Byte length (excluding trailing '\0')
    uint32_t reserved; // Keeps data[] 8-byte aligned at offset 16
    char data[];       // UTF-8 bytes + '\0'
} ObjString;

// heap number (f64)
typedef struct {
    ObjHeader header; // 8 bytes
    double value;     // 8 bytes, offset 8
} ObjHeapNumber;

// when a value / data type is subscribed to, we can increase the refcount (preventing it from being freed)
void rt_retain(int64_t val);
// when a value / data type is unsubscribed from, we can decrease the refcount (allowing it to be freed if it reaches 0)
void rt_release(int64_t val);
// dealing with javascript's schenanigans when it comes to truthy and falsy values
int8_t rt_is_truthy_obj(int64_t val);

int64_t rt_string_new(const char *bytes, uint32_t length);

int64_t rt_number_new(double value);
int64_t rt_box_number(double value);
// arithmetic operations for f64
int64_t rt_add_num(int64_t lhs, int64_t rhs);
int64_t rt_sub_num(int64_t lhs, int64_t rhs);
int64_t rt_mul_num(int64_t lhs, int64_t rhs);
int64_t rt_div_num(int64_t lhs, int64_t rhs);
int8_t  rt_cmp_num(int64_t lhs, int64_t rhs, int32_t op);

int8_t rt_strict_eq(int64_t lhs, int64_t rhs);

#endif