//! The executable embeds every application icon design, in Options picker order, so that a
//! shortcut's Change Icon dialog offers each one (build/windows/application.rc).
#![cfg(windows)]

use midnight_core::AppIcon;
use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

#[test]
fn the_executable_embeds_every_application_icon_in_picker_order() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_midnight-explorer")).unwrap();
    let resources = Resources::of(&exe);
    let groups = resources.ids(RT_GROUP_ICON);
    let expected: Vec<u32> = (1..=AppIcon::ALL.len() as u32).collect();
    assert_eq!(groups, expected, "icon group ids");
    for (icon, group) in AppIcon::ALL.into_iter().zip(groups) {
        let file = std::fs::read(design_file(icon)).unwrap();
        let header = resources.data(RT_GROUP_ICON, group);
        let frames = u16_at(&file, 4) as usize;
        assert_eq!(u16_at(header, 4) as usize, frames, "{icon:?} frame count");
        for frame in 0..frames {
            let entry = &header[6 + frame * 14..];
            let image_id = u16_at(entry, 12) as u32;
            let length = u32_at(&file, 6 + frame * 16 + 8) as usize;
            let offset = u32_at(&file, 6 + frame * 16 + 12) as usize;
            assert_eq!(u32_at(entry, 8) as usize, length, "{icon:?} frame {frame}");
            assert!(
                resources.data(RT_ICON, image_id) == &file[offset..offset + length],
                "{icon:?} frame {frame} differs from {}",
                design_file(icon).display()
            );
        }
    }
}

/// The design's ICO in assets/branding: the default at its root, the others under variants.
fn design_file(icon: AppIcon) -> PathBuf {
    let branding = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/branding");
    match icon {
        AppIcon::HarvestNavigator => branding.join("midnight-explorer.ico"),
        other => branding
            .join("variants")
            .join(other.storage_name())
            .join("midnight-explorer.ico"),
    }
}

/// The resource section of a 64-bit PE image.
struct Resources<'a> {
    image: &'a [u8],
    /// File offset of the resource directory and its RVA.
    base: usize,
    rva: usize,
}

impl<'a> Resources<'a> {
    fn of(image: &'a [u8]) -> Self {
        let pe = u32_at(image, 0x3c) as usize;
        assert_eq!(&image[pe..pe + 4], b"PE\0\0");
        let sections = u16_at(image, pe + 6) as usize;
        let optional = pe + 24;
        assert_eq!(u16_at(image, optional), 0x20b, "PE32+ image");
        let rva = u32_at(image, optional + 112 + 2 * 8) as usize;
        let table = optional + u16_at(image, pe + 20) as usize;
        let base = (0..sections)
            .map(|index| table + index * 40)
            .find_map(|header| {
                let start = u32_at(image, header + 12) as usize;
                let size = u32_at(image, header + 8) as usize;
                (start..start + size)
                    .contains(&rva)
                    .then(|| u32_at(image, header + 20) as usize + (rva - start))
            })
            .expect("a section holds the resource directory");
        Self { image, base, rva }
    }

    /// The (offset, numeric id) entries of the directory at `offset`; names fail the test.
    fn entries(&self, offset: usize) -> Vec<(u32, u32)> {
        let at = self.base + offset;
        let count = u16_at(self.image, at + 12) as usize + u16_at(self.image, at + 14) as usize;
        (0..count)
            .map(|index| {
                let entry = at + 16 + index * 8;
                let name = u32_at(self.image, entry);
                assert_eq!(name & 0x8000_0000, 0, "named resource");
                (name, u32_at(self.image, entry + 4))
            })
            .collect()
    }

    fn subdirectory(&self, offset: usize, id: u32) -> usize {
        let (_, target) = self
            .entries(offset)
            .into_iter()
            .find(|(name, _)| *name == id)
            .unwrap_or_else(|| panic!("no resource {id}"));
        assert_ne!(target & 0x8000_0000, 0, "resource {id} is a directory");
        (target & 0x7fff_ffff) as usize
    }

    fn ids(&self, kind: u32) -> Vec<u32> {
        let names = self.subdirectory(0, kind);
        self.entries(names).into_iter().map(|(id, _)| id).collect()
    }

    /// The bytes of resource `kind`/`id` in its only language.
    fn data(&self, kind: u32, id: u32) -> &'a [u8] {
        let languages = self.subdirectory(self.subdirectory(0, kind), id);
        let [(_, leaf)] = self.entries(languages)[..] else {
            panic!("resource {kind}/{id} has more than one language");
        };
        let leaf = self.base + leaf as usize;
        let start = self.base + (u32_at(self.image, leaf) as usize - self.rva);
        &self.image[start..start + u32_at(self.image, leaf + 4) as usize]
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
