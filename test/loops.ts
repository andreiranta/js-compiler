// 1. while loop with break and continue
let n = 0;
let oddSum = 0;
while (n < 10) {
    n++;
    if (n === 8) {
        break;
    }
    if (n === 2 || n === 4 || n === 6) {
        continue;
    }
    oddSum = oddSum + n; // 1 + 3 + 5 + 7 = 16
}
console.log(oddSum);

// 2. for loop with continue (must advance i++ instead of infinite-looping)
let total = 0;
for (let i = 0; i < 6; i++) {
    if (i === 3) {
        continue;
    }
    total = total + i; // 0 + 1 + 2 + 4 + 5 = 12
}
console.log(total);

// 3. Verify `i` was scoped to the `for` loop
let i = 999;
console.log(i);