fn main() -> std::io::Result<()> {
    // Protocol 3 (image-viewer.json): the metadata is followed by the photo details.
    midnight_image_viewer_sdk::serve_with_exif(midnight_viewer_image::decode)
}
