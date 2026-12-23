let nums = [10];
nums.push(20);
nums.push(30);

console.log(nums.indexOf(20));    // 1
console.log(nums.indexOf(99));    // -1
console.log(nums.indexOf("20"));  // -1 (keeps `nums` unboxed as ArrF64)

let mixed = [];
mixed.push(1);
mixed.push("hi");
mixed.push(true);
console.log(mixed.indexOf("hi")); // 1
console.log(mixed.indexOf(2));    // -1