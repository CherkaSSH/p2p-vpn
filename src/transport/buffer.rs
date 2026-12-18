//! Storage contracts. The adapters in `packet` and `datapath` use `bytes`;
//! the transport algorithms only depend on the indicated byte sequences.
use vstd::prelude::*;

verus! {

pub trait Buffer: Sized {
    spec fn data(&self) -> Seq<u8>;

    fn bytes(&self) -> (s: &[u8])
        ensures s@ == self.data();

    fn from_vec(v: Vec<u8>) -> (b: Self)
        ensures b.data() == v@;

    fn shared(&self, start: usize, end: usize) -> (b: Self)
        requires start <= end <= self.data().len(),
        ensures b.data() == self.data().subrange(start as int, end as int);

    fn advance(&mut self, n: usize)
        requires n <= old(self).data().len(),
        ensures final(self).data() == old(self).data().skip(n as int);

    fn split_prefix(&mut self, len: usize) -> (b: Self)
        requires len <= old(self).data().len(),
        ensures
            b.data() == old(self).data().take(len as int),
            final(self).data() == old(self).data().skip(len as int);
}

pub trait Slab<B: Buffer> {
    spec fn data(&self) -> Seq<u8>;

    fn bytes(&self) -> (s: &[u8])
        ensures s@ == self.data();

    fn reserve(&mut self, needed: usize, preferred: usize)
        requires needed <= preferred, old(self).data().len() + preferred <= isize::MAX,
        ensures final(self).data() == old(self).data();

    fn append(&mut self, bytes: &[u8])
        requires old(self).data().len() + bytes.len() <= isize::MAX,
        ensures final(self).data() == old(self).data() + bytes@;

    fn take_after(&mut self, skip: usize) -> (b: B)
        requires skip <= old(self).data().len(),
        ensures
            b.data() == old(self).data().skip(skip as int),
            final(self).data().len() == 0;
}

} // verus!
