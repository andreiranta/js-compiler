//@ts-nocheck
let u = undefined;
console.log(u, globalThis.undefined, globalThis.globalThis.undefined);
console.log(console.log(1));              // 1, then undefined
console.log(u === undefined, u === false, u === 0); // true false false
console.log(!u, u || 42, u && 42);        // true 42 undefined

function bareReturn() { return; }
function fallthrough() {}
console.log(bareReturn(), fallthrough()); // undefined undefined

function shadow(undefined) {
    return [undefined, globalThis.undefined];
}
console.log(shadow(7));                   // [7, undefined]

let holes = new Array(3);
console.log(holes);                       // [undefined, undefined, undefined]

let nums = [1, 2];
nums.push(undefined);
console.log(nums);                        // [1, 2, undefined]