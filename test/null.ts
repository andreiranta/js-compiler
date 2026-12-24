let n = null;
console.log(n, null);                                   // null null
console.log(n === null, n === undefined, n === false, n === 0); // true false false false
console.log(!n, n || 42, n && 42);                      // true 42 null

let nums = [1, 2];
nums.push(null);
console.log(nums);                                      // [1, 2, null]

let x = null;
x = 123;
console.log(x);                                         // 123