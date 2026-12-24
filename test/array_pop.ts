// ARR_F64 popping
let nums = [1, 2.5, NaN, Infinity];
console.log(nums.pop(), nums.length);
console.log(nums.pop(), nums.length);
console.log(nums.pop(), nums.length);
console.log(nums.pop(), nums.length);
console.log(nums.pop(), nums.length);
console.log(nums.pop(), nums.length);
nums.push(99);
console.log(nums, nums.length);

// ARR_DYN popping
let mixed = ["a", [1, 2], null, undefined];
console.log(mixed.pop(), mixed.length);
console.log(mixed.pop(), mixed.length);
console.log(mixed.pop(), mixed.length);
console.log(mixed.pop(), mixed.length);
console.log(mixed.pop(), mixed.length);

// Temporary/rvalue arrays
console.log([1, 2, 3].pop());
console.log([[1], [2]].pop());

// Discarded return value must not leak
[1.5, [2.5]].pop();

// Arithmetic on popped value
let x = [10, 20].pop();
console.log(x + 5);

// Multi-arg console.log ordering
let c = [1, 2, 3];
console.log(c, c.pop());
let d = [4, 5, 6];
console.log(d.pop(), d);

// Dynamic variable holding an array
let dyn = undefined;
dyn = [7, 8];
console.log(dyn.pop(), dyn.length);
