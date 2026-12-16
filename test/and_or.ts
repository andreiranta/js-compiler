// Value-preserving JS semantics
//@ts-ignore
console.log(10 && 42);
console.log(0 && 42);
//@ts-ignore
console.log("hello" || "fallback");
console.log(0 || "fallback");

// Verify side effects on the RHS are skipped on short-circuit
let calls = 0;

let a = false && (calls = calls + 1);
let b = true || (calls = calls + 1);
console.log(calls);

// Chained logical expressions
let result = false || 0 || 99;
console.log(result);