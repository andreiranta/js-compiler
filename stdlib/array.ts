// @ts-ignore - we get a warning because Array is already defined in lib.es2020.d.ts
class Array<T> {
    declare readonly length: number;
    [index: number]: T;

    indexOf(target: T): number {
        let i = 0;
        while (i < this.length) {
            if (this[i] === target) {
                return i;
            }
            i++;
        }
        return -1;
    }

    push(value: T): number {
        return __rt_array_push(this, value);
    }

    pop(): T | undefined {
        return __rt_array_pop(this);
    }

    shift(): T | undefined {
        return __rt_array_shift(this);
    }
}