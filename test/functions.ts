// @ts-nocheck

// 1. Recursive numeric (pure F64)
function fib(n) {
    if (n <= 1) return n;
    return fib(n - 1) + fib(n - 2);
}
console.log(fib(30));

// 2. Forward call + mutual recursion (mixed F64 param, Dynamic return)
console.log(isEven(10));
function isEven(n) {
    if (n === 0) return true;
    return isOdd(n - 1);
}
function isOdd(n) {
    if (n === 0) return false;
    return isEven(n - 1);
}

// 3. Mixed caller widening + RC ownership check (must end at live=0)
function id(x) {
    return x;
}
console.log(id(42));
console.log(id("hello"));
console.log(id(1.5));

// 4. Bare return / implicit undefined
function maybe(n) {
    if (n < 0) return;
    if (n === 0) return 10;
}
console.log(maybe(-1));
console.log(maybe(0));
console.log(maybe(1));

// 5. Return inside loop with Dynamic local (RC cleanup across scopes)
function pick(flag) {
    let tmp = 1.5;
    let i = 0;
    while (i < 3) {
        if (flag && i === 1) return tmp;
        i++;
    }
    return 2.5;
}
console.log(pick(true));
console.log(pick(false));