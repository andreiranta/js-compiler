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

typedef enum {
    ARR_F64 = 1,
    ARR_DYN = 2,
} ArrayElemKind;

typedef struct {
    uint32_t refcount; // STATIC_REFCOUNT for immortal .rodata literals
    uint16_t type;     // ObjType
    uint16_t flags;    // 0 for now; reserved for future FROZEN / SHARED flags
} ObjHeader;

// memory definitions

// string
typedef struct {
    ObjHeader header;
    uint32_t length;   // UTF-16 code units (excluding trailing 0x0000)
    uint32_t reserved; // Keeps data[] 8-byte aligned at offset 16
    uint16_t data[];   // UTF-16 code units + 0x0000 terminator
} ObjString;

// heap number (f64)
typedef struct {
    ObjHeader header; // 8 bytes
    double value;     // 8 bytes, offset 8
} ObjHeapNumber;

// strictly dense, contiguous array; elem_kind is fixed at allocation
typedef struct {
    ObjHeader header;  // 8 bytes
    uint32_t length;   // offset 8
    uint32_t capacity; // offset 12
    uint8_t elem_kind; // offset 16 (ArrayElemKind)
    void *data;        // offset 24 (double* for ARR_F64, int64_t* for ARR_DYN)
} ObjArray;

// when a value / data type is subscribed to, we can increase the refcount (preventing it from being freed)
void rt_retain(int64_t val);
// when a value / data type is unsubscribed from, we can decrease the refcount (allowing it to be freed if it reaches 0)
void rt_release(int64_t val);
// dealing with javascript's schenanigans when it comes to truthy and falsy values
int8_t rt_is_truthy_obj(int64_t val);

int rt_is_object_ptr(int64_t val);
double rt_to_double(int64_t val);
uint64_t rt_track_alloc(void);

int64_t rt_string_new(const uint16_t *units, uint32_t length);
int64_t rt_string_concat(int64_t a_val, int64_t b_val);
int64_t rt_string_slice(int64_t str_val, double start, double end);
double rt_string_char_code_at(int64_t str_val, double idx);
int64_t rt_string_from_char_code(double code);

int64_t rt_number_new(double value);
int64_t rt_box_number(double value);
// arithmetic operations for f64
int64_t rt_add_num(int64_t lhs, int64_t rhs);
int64_t rt_sub_num(int64_t lhs, int64_t rhs);
int64_t rt_mul_num(int64_t lhs, int64_t rhs);
int64_t rt_div_num(int64_t lhs, int64_t rhs);
int8_t  rt_cmp_num(int64_t lhs, int64_t rhs, int32_t op);

int8_t rt_strict_eq(int64_t lhs, int64_t rhs);

// array operations (v1: ARR_F64 + ARR_DYN, strict bounds checks)
int64_t  rt_array_new_f64(uint32_t length);
int64_t  rt_array_new_dyn(uint32_t length);
int64_t  rt_array_new_undef(double length);
int64_t  rt_array_new_undef_dyn(int64_t len_val);
double   rt_array_push_f64(int64_t arr_val, double item);
double   rt_array_push_dyn(int64_t arr_val, int64_t item);
double   rt_array_push_dyn_checked(int64_t arr_val, int64_t item);
int64_t  rt_array_pop_dyn(int64_t arr_val);
int64_t  rt_array_shift_dyn(int64_t arr_val);
double   rt_get_length(int64_t obj_val);
int64_t  rt_array_get_dyn(int64_t arr_val, int64_t idx_val);
void     rt_array_set_dyn(int64_t arr_val, int64_t idx_val, int64_t item_val);
void     rt_bounds_error(double idx, uint32_t length);
uint32_t rt_check_index_dyn(int64_t idx_val, uint32_t length);

#endif