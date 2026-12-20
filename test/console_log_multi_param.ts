// @ts-nocheck

function inner(v) {
    console.log("inner:", v);
    return v * 2;
}

function id(x) {
    return x;
}

console.log();
console.log(42);
console.log("mixed:", 1, true, 1.5, "ok", undefined_check());

function undefined_check() {
    return;
}

console.log("outer:", inner(3), inner(4));

let tmp = 1.5 && 2.5;
console.log("dup:", tmp, tmp);
console.log("mut:", tmp, (tmp = 99));

console.log(1, id("hi"), id(1.5));