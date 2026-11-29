use std::hash::BuildHasher;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use hashbrown::hash_table::{Entry, HashTable};
use hashbrown::DefaultHashBuilder;
use rkyv::util::AlignedVec;
use rkyv::vec::ArchivedVec;

use manderrow_types::mods::{ArchivedModRef, ModId};

/// A game's mod index, in the chunks that Thunderstore serves it in. It can't be changed once it's
/// created, only replaced, so what is worked out from it holds for as long as its id is the same.
pub struct MemoryModIndex {
    id: u64,
    chunks: Vec<MemoryModIndexChunk>,
    /// The position of each mod, by the hash of its owner and name, which is looked up in the
    /// chunks rather than copied.
    positions: HashTable<ModPosition>,
    hasher: DefaultHashBuilder,
}

/// Where a mod is in a [`MemoryModIndex`].
#[derive(Clone, Copy)]
pub struct ModPosition {
    chunk: u32,
    index: u32,
}

impl MemoryModIndex {
    pub fn new(chunks: Vec<MemoryModIndexChunk>) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let mut index = Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            chunks,
            positions: HashTable::new(),
            hasher: DefaultHashBuilder::default(),
        };
        let positions = index
            .mods()
            .map(|(position, m)| (position, index.hash(&m.owner, &m.name)))
            .collect::<Vec<_>>();
        let mut table = HashTable::with_capacity(positions.len());
        for (position, hash) in positions {
            let m = index.get(position);
            let rehash = |&position: &ModPosition| {
                let m = index.get(position);
                index.hash(&m.owner, &m.name)
            };
            let same = |&other: &ModPosition| {
                let other = index.get(other);
                *other.owner == *m.owner && *other.name == *m.name
            };
            // a mod listed twice is found where it's listed first
            if let Entry::Vacant(entry) = table.entry(hash, same, rehash) {
                entry.insert(position);
            }
        }
        index.positions = table;
        index
    }

    fn hash(&self, owner: &str, name: &str) -> u64 {
        self.hasher.hash_one((owner, name))
    }

    /// The mod with an id, or `None` if it isn't listed.
    pub fn find(&self, id: ModId<'_>) -> Option<&ArchivedModRef<'_>> {
        let (owner, name) = (&*id.owner, &*id.name);
        let position = self.positions.find(self.hash(owner, name), |&position| {
            let m = self.get(position);
            &*m.owner == owner && &*m.name == name
        })?;
        Some(self.get(*position))
    }

    /// Identifies this index among all that have been created.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Every mod in the index, with its position.
    pub fn mods(&self) -> impl Iterator<Item = (ModPosition, &ArchivedModRef<'_>)> {
        self.chunks.iter().enumerate().flat_map(|(chunk, mi)| {
            mi.mods().iter().enumerate().map(move |(index, m)| {
                let position = ModPosition {
                    chunk: chunk as u32,
                    index: index as u32,
                };
                (position, m)
            })
        })
    }

    /// The mod at a position in this index.
    pub fn get(&self, position: ModPosition) -> &ArchivedModRef<'_> {
        &self.chunks[position.chunk as usize].mods()[position.index as usize]
    }
}

impl Default for MemoryModIndex {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

pub struct MemoryModIndexChunk {
    data: NonNull<[u8]>,
    mods: &'static ArchivedVec<ArchivedModRef<'static>>,
}

impl MemoryModIndexChunk {
    pub fn new<F, E>(mut data: AlignedVec<16>, mods_constructor: F) -> Result<Self, E>
    where
        F: for<'a> FnOnce(&'a [u8]) -> Result<&'a ArchivedVec<ArchivedModRef<'a>>, E>,
    {
        data.shrink_to_fit();
        let data_ptr = NonNull::from(data.as_mut_slice());
        std::mem::forget(data);
        Ok(Self {
            data: data_ptr,
            mods: mods_constructor(unsafe { data_ptr.as_ref() })?,
        })
    }
}

impl MemoryModIndexChunk {
    pub fn mods(&self) -> &ArchivedVec<ArchivedModRef<'_>> {
        // SAFETY: i have a hunch the lifetime issue is a non-issue
        unsafe { NonNull::from(self.mods).cast().as_ref() }
    }
}

unsafe impl Send for MemoryModIndexChunk {}
unsafe impl Sync for MemoryModIndexChunk {}

impl Drop for MemoryModIndexChunk {
    fn drop(&mut self) {
        unsafe {
            let ptr = self.data.as_mut().as_mut_ptr();
            let layout =
                std::alloc::Layout::from_size_align_unchecked(self.data.as_ref().len(), 16);
            std::alloc::dealloc(ptr, layout);
        }
    }
}
