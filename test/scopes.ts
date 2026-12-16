let x = 10;
let outer = 100;

{
    let x = 25;
    outer = outer + 50;
    console.log(x);
    console.log(outer);
}

console.log(x);
console.log(outer);