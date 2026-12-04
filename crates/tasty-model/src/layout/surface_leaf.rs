//! A surface leaf: the logical descriptor and the slot for the kind instance this leaf holds.
//!
//! The descriptor stays a plain value (clone, compare, serialize). The slot is runtime-only and is
//! empty until an installer puts an instance in, because projection creates leaves before the
//! instance exists. Moving the leaf moves the slot with it; changing the descriptor leaves it alone.
use std::ops::Deref;

use crate::{Surface, SurfaceDescriptor};

pub struct SurfaceLeaf {
    descriptor: SurfaceDescriptor,
    object: Option<Box<dyn Surface>>,
    /// This leaf's node key. Moving the leaf moves the key; changing the descriptor leaves it alone.
    key: crate::OwnedNodeKey,
}

impl SurfaceLeaf {
    pub fn new(descriptor: SurfaceDescriptor) -> Self {
        Self {
            descriptor,
            object: None,
            key: crate::OwnedNodeKey::allocate(),
        }
    }

    /// Exchanges node keys with `other` (mirror key handover only).
    pub(crate) fn swap_key(&mut self, other: &mut Self) {
        self.key.swap(&mut other.key);
    }

    /// This leaf's node key.
    pub fn key(&self) -> crate::NodeKey {
        self.key.get()
    }

    pub fn descriptor(&self) -> &SurfaceDescriptor {
        &self.descriptor
    }

    /// Descriptor only. The slot cannot be reached through this borrow.
    pub fn descriptor_mut(&mut self) -> &mut SurfaceDescriptor {
        &mut self.descriptor
    }

    pub fn into_descriptor(self) -> SurfaceDescriptor {
        self.descriptor
    }

    pub fn object(&self) -> Option<&dyn Surface> {
        self.object.as_deref()
    }

    pub fn object_mut(&mut self) -> Option<&mut (dyn Surface + 'static)> {
        self.object.as_deref_mut()
    }

    pub fn has_object(&self) -> bool {
        self.object.is_some()
    }

    /// Puts an instance in the slot and returns the one it displaced.
    pub fn replace_object(&mut self, object: Box<dyn Surface>) -> Option<Box<dyn Surface>> {
        self.object.replace(object)
    }

    pub fn take_object(&mut self) -> Option<Box<dyn Surface>> {
        self.object.take()
    }
}

impl Deref for SurfaceLeaf {
    type Target = SurfaceDescriptor;
    fn deref(&self) -> &SurfaceDescriptor {
        &self.descriptor
    }
}

impl From<SurfaceDescriptor> for SurfaceLeaf {
    fn from(descriptor: SurfaceDescriptor) -> Self {
        Self::new(descriptor)
    }
}
