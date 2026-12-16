let score = 85;
let grade = "F";

if (score >= 90) {
    grade = "A";
} else if (score >= 80) {
    grade = "B";
} else {
    grade = "C";
}

console.log(grade);

let zero = 0;
if (zero) {
    console.log("should not print");
} else {
    console.log("0 is falsy in JS!");
}