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