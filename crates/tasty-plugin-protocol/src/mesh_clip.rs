//! Trim oversized single-line text meshes before forwarding paint from a headless
//! host. The host has no egui dependency. Keep the wire format, texture updates,
//! triangle order and the original positions of all potentially visible vertices.

use tasty_type_geometry::length::{LogicalPx, PhysicalPx};

pub(crate) const MAGIC: [u8; 4] = *b"TMSH";
pub(crate) const WIRE_VERSION: u16 = 2;
// Version 2 stores native-endian POD vertices and indices behind little-endian counts.
const STRIDE: usize = 20;
#[cfg(feature = "egui-mesh")]
const _: () = {
    use egui::epaint::Vertex;
    assert!(std::mem::size_of::<Vertex>() == STRIDE);
    assert!(std::mem::offset_of!(Vertex, pos) == 0);
};

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// Returns a smaller frame only when a large mesh contains geometry wholly
/// outside its horizontal clip. Unrecognized layouts pass through unchanged.
pub fn compact_paint(bytes: &[u8], threshold: usize) -> Option<Vec<u8>> {
    if bytes.len() <= threshold
        || bytes.get(..4)? != MAGIC
        || bytes.get(4..6)? != WIRE_VERSION.to_le_bytes()
        || bytes.get(6..8)? != (STRIDE as u16).to_le_bytes()
    {
        return None;
    }
    let scale = f32::from_bits(word(bytes, 8)?);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let mut rest = bytes.get(16..)?;
    let mut out = Vec::new();
    let mut copied = 0;
    for _ in 0..word(bytes, 12)? {
        // Clip rectangle (16), texture ID (9), vertex count and index count.
        let left = LogicalPx(f32::from_bits(word(rest, 0)?));
        let right = LogicalPx(f32::from_bits(word(rest, 8)?));
        let nv = word(rest, 25)? as usize;
        let ni = word(rest, 29)? as usize;
        let vertices = 33usize.checked_add(nv.checked_mul(STRIDE)?)?;
        let end = vertices.checked_add(ni.checked_mul(4)?)?;
        let (mesh, tail) = rest.split_at_checked(end)?;
        rest = tail;
        if end <= threshold || !ni.is_multiple_of(3) {
            continue;
        }
        let Some((points, indices)) =
            visible_geometry(&mesh[33..vertices], &mesh[vertices..], left, right, scale)
        else {
            continue;
        };
        let offset = bytes.len() - tail.len() - end;
        out.extend_from_slice(&bytes[copied..offset + 25]);
        out.extend_from_slice(&((points.len() / STRIDE) as u32).to_le_bytes());
        out.extend_from_slice(&((indices.len() / 4) as u32).to_le_bytes());
        out.extend_from_slice(&points);
        out.extend_from_slice(&indices);
        copied = offset + end;
    }
    if copied == 0 {
        return None;
    }
    out.extend_from_slice(&bytes[copied..]);
    Some(out)
}

fn visible_geometry(
    vertices: &[u8],
    indices: &[u8],
    left: LogicalPx,
    right: LogicalPx,
    scale: f32,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut remap = vec![u32::MAX; vertices.len() / STRIDE];
    let mut kept = Vec::new();
    let mut points = Vec::new();
    for triangle in indices.chunks_exact(12) {
        let index = |offset| u32::from_ne_bytes(triangle[offset..offset + 4].try_into().unwrap());
        let ids = [index(0), index(4), index(8)];
        let x = |id: u32| {
            let vertex = vertices.get((id as usize).checked_mul(STRIDE)?..)?;
            Some(LogicalPx(f32::from_ne_bytes(
                vertex.get(..4)?.try_into().ok()?,
            )))
        };
        let positions = [x(ids[0])?, x(ids[1])?, x(ids[2])?];
        // The scissor edges round to device pixels, so keep subpixel overlaps.
        if positions
            .iter()
            .all(|v| (left - *v).to_physical(scale) > PhysicalPx(1.0))
            || positions
                .iter()
                .all(|v| (*v - right).to_physical(scale) > PhysicalPx(1.0))
        {
            continue;
        }
        for id in ids {
            let index = remap.get_mut(id as usize)?;
            if *index == u32::MAX {
                *index = (points.len() / STRIDE) as u32;
                let start = id as usize * STRIDE;
                points.extend_from_slice(&vertices[start..start + STRIDE]);
            }
            kept.extend_from_slice(&index.to_ne_bytes());
        }
    }
    (kept.len() < indices.len()).then_some((points, kept))
}
