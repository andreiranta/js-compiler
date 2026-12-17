let n = 100;
let a = 1;
let b = 1;

for (let i = 2; i < n; i++) {
    let c = a + b;
    console.log(c);
    a = b;
    b = c;
}