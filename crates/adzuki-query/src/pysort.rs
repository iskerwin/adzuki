//! Python's `list.sort()`: CPython 3.14's timsort, written again from its description in `Objects/listobject.c`.
//!
//! beanquery orders rows with `list.sort()`, comparing with `<` only. For values in a total order any stable sort gives
//! the same result, but frozensets (`<` is "proper subset") and Beancount's inventories are only partly ordered, and
//! then the result depends on which pairs the algorithm compares, in which order. So the same algorithm is used here:
//! natural runs (descending ones reversed, keeping equal elements stable), extended to `minrun` by binary insertion,
//! merged by the "powersort" policy, with galloping.

const MIN_GALLOP: usize = 7;
const MAX_MINRUN: usize = 64;

struct Run {
    base: usize,
    len: usize,
    power: u32,
}

struct Sort<'a, T, F> {
    v: &'a mut [T],
    lt: F,
    min_gallop: usize,
    pending: Vec<Run>,
}

/// Sorts `v` as `list.sort(reverse=reverse)` does, `lt` being Python's `<` on two elements.
pub fn sort<T: Copy, F: FnMut(&T, &T) -> bool>(v: &mut [T], lt: F, reverse: bool) {
    let n = v.len();
    if n < 2 {
        return;
    }
    if reverse {
        v.reverse();
    }
    let mut s = Sort {
        v,
        lt,
        min_gallop: MIN_GALLOP,
        pending: Vec::new(),
    };
    let minrun = compute_minrun(n);
    let (mut lo, mut remaining) = (0, n);
    while remaining > 0 {
        let mut run = s.count_run(lo, remaining);
        if run < minrun {
            let force = remaining.min(minrun);
            s.binarysort(lo, force, run);
            run = force;
        }
        s.found_new_run(run, n);
        s.pending.push(Run {
            base: lo,
            len: run,
            power: 0,
        });
        lo += run;
        remaining -= run;
    }
    s.force_collapse();
    if reverse {
        s.v.reverse();
    }
}

fn compute_minrun(mut n: usize) -> usize {
    let mut r = 0;
    while n >= MAX_MINRUN {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

/// The depth in the merge tree of the boundary between two adjacent runs (`powerloop`).
fn powerloop(s1: usize, n1: usize, n2: usize, n: usize) -> u32 {
    let mut result = 0;
    let mut a = 2 * s1 + n1;
    let mut b = a + n1 + n2;
    loop {
        result += 1;
        if a >= n {
            a -= n;
            b -= n;
        } else if b >= n {
            break;
        }
        a <<= 1;
        b <<= 1;
    }
    result
}

impl<T: Copy, F: FnMut(&T, &T) -> bool> Sort<'_, T, F> {
    fn lt(&mut self, a: T, b: T) -> bool {
        (self.lt)(&a, &b)
    }

    /// The length of the run at `lo`, made ascending in place.
    fn count_run(&mut self, lo: usize, remaining: usize) -> usize {
        let mut n = 1;
        while n < remaining {
            if self.lt(self.v[lo + n], self.v[lo + n - 1]) {
                break;
            }
            n += 1;
        }
        if n == remaining {
            return n;
        }
        if n > 1 {
            if self.lt(self.v[lo], self.v[lo + n - 1]) {
                return n;
            }
            // all equal: the start of a descending run
            self.v[lo..lo + n].reverse();
        }
        n += 1;
        // the descending run, its stretches of equal elements reversed now and back again with the whole run
        let mut neq = 0;
        while n < remaining {
            if self.lt(self.v[lo + n], self.v[lo + n - 1]) {
                if neq > 0 {
                    self.v[lo + n - neq - 1..lo + n].reverse();
                    neq = 0;
                }
            } else if self.lt(self.v[lo + n - 1], self.v[lo + n]) {
                break;
            } else {
                neq += 1;
            }
            n += 1;
        }
        if neq > 0 {
            self.v[lo + n - neq - 1..lo + n].reverse();
        }
        self.v[lo..lo + n].reverse();
        while n < remaining {
            if self.lt(self.v[lo + n], self.v[lo + n - 1]) {
                break;
            }
            n += 1;
        }
        n
    }

    /// Binary insertion of `v[lo + ok .. lo + n]` into the sorted `v[lo .. lo + ok]`.
    fn binarysort(&mut self, lo: usize, n: usize, ok: usize) {
        for i in ok.max(1)..n {
            let pivot = self.v[lo + i];
            let (mut l, mut r) = (0, i);
            while l < r {
                let m = (l + r) >> 1;
                if self.lt(pivot, self.v[lo + m]) {
                    r = m;
                } else {
                    l = m + 1;
                }
            }
            self.v.copy_within(lo + l..lo + i, lo + l + 1);
            self.v[lo + l] = pivot;
        }
    }

    fn found_new_run(&mut self, n2: usize, total: usize) {
        if let Some(last) = self.pending.last() {
            let power = powerloop(last.base, last.len, n2, total);
            while self.pending.len() > 1 && self.pending[self.pending.len() - 2].power > power {
                self.merge_at(self.pending.len() - 2);
            }
            if let Some(last) = self.pending.last_mut() {
                last.power = power;
            }
        }
    }

    fn force_collapse(&mut self) {
        while self.pending.len() > 1 {
            let mut n = self.pending.len() - 2;
            if n > 0 && self.pending[n - 1].len < self.pending[n + 1].len {
                n -= 1;
            }
            self.merge_at(n);
        }
    }

    fn merge_at(&mut self, i: usize) {
        let (mut sa, mut na) = (self.pending[i].base, self.pending[i].len);
        let (sb, nb) = (self.pending[i + 1].base, self.pending[i + 1].len);
        self.pending[i].len = na + nb;
        if i + 3 == self.pending.len() {
            let next = self.pending.remove(i + 2);
            self.pending[i + 1] = next;
        } else {
            self.pending.pop();
        }
        // where b's first element goes in a: what's before is already in place
        let k = gallop_right(&mut self.lt, self.v[sb], &self.v[sa..sa + na], 0);
        sa += k;
        na -= k;
        if na == 0 {
            return;
        }
        // where a's last element goes in b: what's after is already in place
        let nb = gallop_left(
            &mut self.lt,
            self.v[sa + na - 1],
            &self.v[sb..sb + nb],
            nb - 1,
        );
        if nb == 0 {
            return;
        }
        if na <= nb {
            self.merge_lo(sa, na, sb, nb);
        } else {
            self.merge_hi(sa, na, sb, nb);
        }
    }

    /// Merges the runs `v[sa..sa+na]` and `v[sb..sb+nb]` (adjacent, `na <= nb`), from the left.
    fn merge_lo(&mut self, sa: usize, mut na: usize, sb: usize, mut nb: usize) {
        let tmp: Vec<T> = self.v[sa..sa + na].to_vec();
        let (mut pa, mut pb, mut dest) = (0usize, sb, sa);
        self.v[dest] = self.v[pb];
        dest += 1;
        pb += 1;
        nb -= 1;
        let copy_b = |s: &mut Self, pa: usize, pb: usize, dest: usize, nb: usize| {
            s.v.copy_within(pb..pb + nb, dest);
            s.v[dest + nb] = tmp[pa];
        };
        if nb == 0 {
            self.v[dest..dest + na].copy_from_slice(&tmp[pa..pa + na]);
            return;
        }
        if na == 1 {
            return copy_b(self, pa, pb, dest, nb);
        }
        let mut min_gallop = self.min_gallop;
        loop {
            let (mut acount, mut bcount) = (0usize, 0usize);
            loop {
                if self.lt(self.v[pb], tmp[pa]) {
                    self.v[dest] = self.v[pb];
                    dest += 1;
                    pb += 1;
                    bcount += 1;
                    acount = 0;
                    nb -= 1;
                    if nb == 0 {
                        self.v[dest..dest + na].copy_from_slice(&tmp[pa..pa + na]);
                        return;
                    }
                    if bcount >= min_gallop {
                        break;
                    }
                } else {
                    self.v[dest] = tmp[pa];
                    dest += 1;
                    pa += 1;
                    acount += 1;
                    bcount = 0;
                    na -= 1;
                    if na == 1 {
                        return copy_b(self, pa, pb, dest, nb);
                    }
                    if acount >= min_gallop {
                        break;
                    }
                }
            }
            min_gallop += 1;
            loop {
                min_gallop -= usize::from(min_gallop > 1);
                self.min_gallop = min_gallop;
                let k = gallop_right(&mut self.lt, self.v[pb], &tmp[pa..pa + na], 0);
                acount = k;
                if k > 0 {
                    self.v[dest..dest + k].copy_from_slice(&tmp[pa..pa + k]);
                    dest += k;
                    pa += k;
                    na -= k;
                    if na == 1 {
                        return copy_b(self, pa, pb, dest, nb);
                    }
                    if na == 0 {
                        return;
                    }
                }
                self.v[dest] = self.v[pb];
                dest += 1;
                pb += 1;
                nb -= 1;
                if nb == 0 {
                    self.v[dest..dest + na].copy_from_slice(&tmp[pa..pa + na]);
                    return;
                }
                let k = gallop_left(&mut self.lt, tmp[pa], &self.v[pb..pb + nb], 0);
                bcount = k;
                if k > 0 {
                    self.v.copy_within(pb..pb + k, dest);
                    dest += k;
                    pb += k;
                    nb -= k;
                    if nb == 0 {
                        self.v[dest..dest + na].copy_from_slice(&tmp[pa..pa + na]);
                        return;
                    }
                }
                self.v[dest] = tmp[pa];
                dest += 1;
                pa += 1;
                na -= 1;
                if na == 1 {
                    return copy_b(self, pa, pb, dest, nb);
                }
                if acount < MIN_GALLOP && bcount < MIN_GALLOP {
                    break;
                }
            }
            min_gallop += 1;
            self.min_gallop = min_gallop;
        }
    }

    /// Merges the runs `v[sa..sa+na]` and `v[sb..sb+nb]` (adjacent, `na > nb`), from the right.
    fn merge_hi(&mut self, sa: usize, mut na: usize, sb: usize, mut nb: usize) {
        let tmp: Vec<T> = self.v[sb..sb + nb].to_vec();
        // indices that may step one below the start, hence signed
        let mut dest = (sb + nb - 1) as isize;
        let mut pa = (sa + na - 1) as isize;
        let mut pb = nb as isize - 1;
        let at = |i: isize| i as usize;
        self.v[at(dest)] = self.v[at(pa)];
        dest -= 1;
        pa -= 1;
        na -= 1;
        let succeed = |s: &mut Self, dest: isize, nb: usize| {
            if nb > 0 {
                let start = at(dest - (nb as isize - 1));
                s.v[start..start + nb].copy_from_slice(&tmp[..nb]);
            }
        };
        let copy_a = |s: &mut Self, dest: isize, pa: isize, pb: isize, na: usize| {
            let (from, to) = (at(pa + 1 - na as isize), at(dest + 1 - na as isize));
            s.v.copy_within(from..from + na, to);
            s.v[at(dest - na as isize)] = tmp[at(pb)];
        };
        if na == 0 {
            return succeed(self, dest, nb);
        }
        if nb == 1 {
            return copy_a(self, dest, pa, pb, na);
        }
        let mut min_gallop = self.min_gallop;
        loop {
            let (mut acount, mut bcount) = (0usize, 0usize);
            loop {
                if self.lt(tmp[at(pb)], self.v[at(pa)]) {
                    self.v[at(dest)] = self.v[at(pa)];
                    dest -= 1;
                    pa -= 1;
                    acount += 1;
                    bcount = 0;
                    na -= 1;
                    if na == 0 {
                        return succeed(self, dest, nb);
                    }
                    if acount >= min_gallop {
                        break;
                    }
                } else {
                    self.v[at(dest)] = tmp[at(pb)];
                    dest -= 1;
                    pb -= 1;
                    bcount += 1;
                    acount = 0;
                    nb -= 1;
                    if nb == 1 {
                        return copy_a(self, dest, pa, pb, na);
                    }
                    if bcount >= min_gallop {
                        break;
                    }
                }
            }
            min_gallop += 1;
            loop {
                min_gallop -= usize::from(min_gallop > 1);
                self.min_gallop = min_gallop;
                let k = na - gallop_right(&mut self.lt, tmp[at(pb)], &self.v[sa..sa + na], na - 1);
                acount = k;
                if k > 0 {
                    dest -= k as isize;
                    pa -= k as isize;
                    self.v.copy_within(at(pa + 1)..at(pa + 1) + k, at(dest + 1));
                    na -= k;
                    if na == 0 {
                        return succeed(self, dest, nb);
                    }
                }
                self.v[at(dest)] = tmp[at(pb)];
                dest -= 1;
                pb -= 1;
                nb -= 1;
                if nb == 1 {
                    return copy_a(self, dest, pa, pb, na);
                }
                let k = nb - gallop_left(&mut self.lt, self.v[at(pa)], &tmp[..nb], nb - 1);
                bcount = k;
                if k > 0 {
                    dest -= k as isize;
                    pb -= k as isize;
                    let (from, to) = (at(pb + 1), at(dest + 1));
                    self.v[to..to + k].copy_from_slice(&tmp[from..from + k]);
                    nb -= k;
                    if nb == 1 {
                        return copy_a(self, dest, pa, pb, na);
                    }
                    if nb == 0 {
                        return succeed(self, dest, nb);
                    }
                }
                self.v[at(dest)] = self.v[at(pa)];
                dest -= 1;
                pa -= 1;
                na -= 1;
                if na == 0 {
                    return succeed(self, dest, nb);
                }
                if acount < MIN_GALLOP && bcount < MIN_GALLOP {
                    break;
                }
            }
            min_gallop += 1;
            self.min_gallop = min_gallop;
        }
    }
}

/// Where `key` goes in the sorted `a`, before any element equal to it: `a[k-1] < key <= a[k]`, searched from `hint`.
fn gallop_left<T: Copy, F: FnMut(&T, &T) -> bool>(
    lt: &mut F,
    key: T,
    a: &[T],
    hint: usize,
) -> usize {
    let n = a.len() as isize;
    let hint = hint as isize;
    let (mut lastofs, mut ofs): (isize, isize) = (0, 1);
    let at = |i: isize| &a[i as usize];
    if lt(at(hint), &key) {
        let maxofs = n - hint;
        while ofs < maxofs {
            if lt(at(hint + ofs), &key) {
                lastofs = ofs;
                ofs = (ofs << 1) + 1;
            } else {
                break;
            }
        }
        ofs = ofs.min(maxofs);
        lastofs += hint;
        ofs += hint;
    } else {
        let maxofs = hint + 1;
        while ofs < maxofs {
            if lt(at(hint - ofs), &key) {
                break;
            }
            lastofs = ofs;
            ofs = (ofs << 1) + 1;
        }
        ofs = ofs.min(maxofs);
        let k = lastofs;
        lastofs = hint - ofs;
        ofs = hint - k;
    }
    lastofs += 1;
    while lastofs < ofs {
        let m = lastofs + ((ofs - lastofs) >> 1);
        if lt(at(m), &key) {
            lastofs = m + 1;
        } else {
            ofs = m;
        }
    }
    ofs as usize
}

/// Where `key` goes in the sorted `a`, after any element equal to it: `a[k-1] <= key < a[k]`, searched from `hint`.
fn gallop_right<T: Copy, F: FnMut(&T, &T) -> bool>(
    lt: &mut F,
    key: T,
    a: &[T],
    hint: usize,
) -> usize {
    let n = a.len() as isize;
    let hint = hint as isize;
    let (mut lastofs, mut ofs): (isize, isize) = (0, 1);
    let at = |i: isize| &a[i as usize];
    if lt(&key, at(hint)) {
        let maxofs = hint + 1;
        while ofs < maxofs {
            if lt(&key, at(hint - ofs)) {
                lastofs = ofs;
                ofs = (ofs << 1) + 1;
            } else {
                break;
            }
        }
        ofs = ofs.min(maxofs);
        let k = lastofs;
        lastofs = hint - ofs;
        ofs = hint - k;
    } else {
        let maxofs = n - hint;
        while ofs < maxofs {
            if lt(&key, at(hint + ofs)) {
                break;
            }
            lastofs = ofs;
            ofs = (ofs << 1) + 1;
        }
        ofs = ofs.min(maxofs);
        lastofs += hint;
        ofs += hint;
    }
    lastofs += 1;
    while lastofs < ofs {
        let m = lastofs + ((ofs - lastofs) >> 1);
        if lt(&key, at(m)) {
            ofs = m;
        } else {
            lastofs = m + 1;
        }
    }
    ofs as usize
}

#[cfg(test)]
mod tests {
    use super::sort;

    /// For a total order the result is a stable sort's (`oracle/queries.bql` compares partial orders with Python's).
    #[test]
    fn total_orders_sort_stably() {
        let mut v: Vec<(u32, usize)> = (0..300).map(|i| ((i * 7919 % 13) as u32, i)).collect();
        let mut want = v.clone();
        want.sort_by_key(|x| x.0);
        sort(&mut v, |a, b| a.0 < b.0, false);
        assert_eq!(v, want);
        let mut v: Vec<(u32, usize)> = (0..300).map(|i| ((i * 7919 % 13) as u32, i)).collect();
        let mut want = v.clone();
        want.sort_by_key(|x| std::cmp::Reverse(x.0));
        sort(&mut v, |a, b| a.0 < b.0, true);
        assert_eq!(v, want);
    }
}
