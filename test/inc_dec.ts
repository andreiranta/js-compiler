let i = 10;

console.log(i++); // prints 10, i becomes 11
console.log(i);   // prints 11
console.log(++i); // i becomes 12, prints 12

console.log(i--); // prints 12, i becomes 11
console.log(--i); // i becomes 10, prints 10

// Left-to-right evaluation order check: 10 + 12 = 22
let sum = i++ + ++i;
console.log(sum); // prints 22
console.log(i);   // prints 12

// floats
let x = 2147483647;
console.log(x++);       // 2147483647 (promotes x to ObjHeapNumber 2147483648)
console.log(x);         // 2147483648
console.log(++x);       // 2147483649
console.log(--x);       // 2147483648
console.log(--x);       // 2147483647 (demotes back to inline TAG_I32)

let f = 1.5;
console.log(f++);       // 1.5
console.log(f);         // 2.5
console.log(--f);       // 1.5

let negZero = -0;
console.log(++negZero); // 1 (demotes to inline TAG_I32)