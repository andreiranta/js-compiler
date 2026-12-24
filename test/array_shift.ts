// ARR_F64 shifting
let nums = [1, 2.5, NaN, Infinity];
console.log(nums.shift(), nums.length);
console.log(nums.shift(), nums.length);
console.log(nums.shift(), nums.length);
console.log(nums.shift(), nums.length);
console.log(nums.shift(), nums.length);
console.log(nums.shift(), nums.length);
nums.push(7);
nums.push(8);
console.log(nums.shift(), nums, nums.length);

// ARR_DYN shifting
let mixed = ["a", [1, 2], null, undefined];
console.log(mixed.shift(), mixed.length);
console.log(mixed.shift(), mixed.length);
console.log(mixed.shift(), mixed.length);
console.log(mixed.shift(), mixed.length);
console.log(mixed.shift(), mixed.length);

// Single-element arrays
console.log([42].shift());
console.log([[7]].shift());

// Temporary/rvalue arrays
console.log([1, 2, 3].shift());
console.log([[1], [2]].shift());

// Discarded return value must not leak
[1.5, [2.5]].shift();

// Arithmetic on shifted value
let x = [10, 20].shift();
console.log(x + 5);

// Multi-arg console.log ordering
let c = [1, 2, 3];
console.log(c, c.shift());
let d = [4, 5, 6];
console.log(d.shift(), d);

// Dynamic variable holding an array
let dyn = undefined;
dyn = [7, 8];
console.log(dyn.shift(), dyn.length);
