// @ts-nocheck

// 1. Pure ARR_F64 (should allocate ONLY the array header, zero ObjHeapNumbers)
let nums = [1.5, 2.5, 3.5];
nums.push(4.5);
console.log(nums.length, nums[0] + nums[3], nums);

// 2. Empty literal inferred as ARR_F64 + passed to function
function sum(arr) {
    let total = 0;
    for (let i = 0; i < arr.length; i++) {
        total = total + arr[i];
    }
    return total;
}
let growing = [];
for (let i = 1; i <= 5; i++) {
    growing.push(i * 1.5);
}
console.log(sum(growing), growing);

// 3. new Array(n) filled with undefined (ARR_DYN)
let u = new Array(3);
console.log(u.length, u);
let written = (u[1] = 1.5);
console.log(written, u);
u[1] = u[1]; // self-assign RC check
console.log(u);

// 4. Backward alias widening
let aliased = [1, 2];
let alias2 = aliased;
alias2.push("hi");
console.log(aliased, alias2, aliased === alias2);

// 5. Nested arrays (outer ARR_DYN forces inner sites to ARR_DYN)
let grid = [[1, 2], [3, 4]];
grid[0].push("x");
console.log(grid);

// 6. Dynamic escape through mixed function
function id(x) {
    return x;
}
let escaped = id([10, 20]);
console.log(id("ok"), escaped, escaped[1]);

// 7. Truthiness & resize-during-eval
let empty = [];
console.log(!empty, empty === []);
nums[0] = nums.push(5.5);
console.log(nums);

let a = [10, 20];
let b = [30, 40, 50];
console.log(a[(a = b).length - 2], a); // must print: 20 [30, 40, 50], ending at (live=0)