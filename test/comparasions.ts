// @ts-nocheck

let x = 10;
let y = -5;

console.log(x > y);
console.log(y < 0);
console.log(x <= 10);
console.log(x === 10);
console.log(x === y);
console.log(x === true);

let a = 3.14;
let b = 3.14;
console.log(a === a);               // true
console.log(a === b);               // true
console.log(3.14 === 3.14);         // true
console.log(0.1 + 0.2 === 0.3);     // false
console.log(0 === -0);              // true
console.log(2147483647 + 1 === 2147483648); // true

let nan = 0 / 0;
console.log(nan === nan);           // false
console.log(nan !== nan);           // true

console.log("hello" === "hello");   // true
console.log("hello" === "world");   // false
console.log("" === "");             // true
console.log("hello" !== "world");   // true

console.log("1" === 1);             // false
console.log(true === 1);            // false
console.log(false === 0);           // false