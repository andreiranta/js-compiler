// undefined
console.log(undefined, globalThis.undefined);
console.log(console.log(1));
console.log(undefined === undefined, !undefined, undefined || 42, undefined && 42);

function bareReturn() {
    return;
}
function fallthrough() {}
console.log(bareReturn(), fallthrough());

function shadowUndefined(undefined) {
    return [undefined, globalThis.undefined];
}
console.log(shadowUndefined(7));

let holes = new Array(3);
console.log(holes);

let undefArr = [1, 2];
undefArr.push(undefined);
console.log(undefArr);

// null
console.log(null === null, null === undefined, !null, null || 42, null && 42);

let nullArr = [1, 2];
nullArr.push(null);
console.log(nullArr);

let nullable = null;
nullable = 123;
console.log(nullable);

// NaN / Infinity / -Infinity
console.log(NaN, Infinity, -Infinity);
console.log(globalThis.NaN, globalThis.Infinity);
console.log(NaN === NaN, Infinity === Infinity, -Infinity === -Infinity);
console.log(!NaN, !Infinity);

function shadowNumbers(NaN, Infinity) {
    return [NaN, Infinity, globalThis.NaN, globalThis.Infinity];
}
console.log(shadowNumbers(1, 2));

let numericArr = [1, 2];
numericArr.push(NaN);
numericArr.push(Infinity);
console.log(numericArr);

let boxed = undefined;
boxed = NaN;
console.log(boxed, boxed === NaN);
boxed = Infinity;
console.log(boxed, boxed === Infinity);

// uninitialized let
let x;
console.log(x, x === undefined);

let n;
n = 42;
console.log(n);

let s;
if (true) {
    s = "hi";
}
console.log(s);

let maybeArr;
if (false) {
    maybeArr = [1, 2];
}
console.log(maybeArr);

let a;
let b = a;
b = 1;
console.log(a, b);

for (let i; i === undefined; ) {
    i = 5;
    console.log(i);
}

let last;
for (let k = 0; k < 2; k++) {
    let inner;
    console.log(inner);
    inner = [k];
    last = inner;
}
console.log(last);

let arr;
arr = [1, 2];
arr.push(3);
console.log(arr);

let y = 1;
y = 2;
console.log(y);
