//! Reading the two versions of an image that a tab compares. They are shown by Horizon's `ImagePairView`.

use std::path::PathBuf;

use horizon_ui::image_tools::ImageVersion;

use super::picture::{LoadedPicture, file_size_text};

/// The bytes of one version of a file, and what that version is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// The file, which says what kind of image it is.
    pub path: PathBuf,
    pub caption: String,
    /// `None` when there is no such file in this version.
    pub bytes: Option<Vec<u8>>,
}

impl Version {
    /// Reads the image, or finds out why it can't be shown.
    #[must_use]
    pub fn read(self) -> ImageVersion {
        let facts = self.bytes.as_ref().map(|bytes| file_size_text(bytes.len() as u64));
        let image = self.bytes.map(|bytes| {
            if bytes.starts_with(b"version https://git-lfs.") {
                return Err("This version is stored in Git LFS and isn't on this PC.".to_owned());
            }
            let picture = LoadedPicture::from_bytes(&self.path, &bytes, None);
            picture.map(|picture| picture.image).map_err(|why| why.to_string())
        });
        ImageVersion { caption: self.caption, facts: facts.unwrap_or_default(), image }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidl_project::model::game2d::png::encode as png;

    #[test]
    fn a_version_is_read_or_says_why_it_cannot_be() {
        let read = |bytes: Option<Vec<u8>>| {
            let version = Version { path: PathBuf::from("a.png"), caption: "Index".to_owned(), bytes };
            let read = version.read();
            assert_eq!(read.caption, "Index");
            (read.facts, read.image.map(|image| image.map(|image| (image.width(), image.height()))))
        };
        assert_eq!(read(None), (String::new(), None));
        let red = png(4, 2, |_, _| [200, 0, 0, 255]);
        assert_eq!(read(Some(red.clone())), (format!("{} B", red.len()), Some(Ok((4, 2)))));

        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 1\n".to_vec();
        for (bytes, part) in [(pointer, "Git LFS"), (b"no image".to_vec(), "could not be read")] {
            let (_, Some(Err(why))) = read(Some(bytes)) else { panic!("no image") };
            assert!(why.contains(part), "{why}");
        }
    }
}
