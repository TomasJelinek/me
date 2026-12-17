//! An image's photo details as the image viewer shows them: the rows of its Exif panel,
//! the summary of its Exif button's tooltip, the capture time of the image's tooltip
//! and where it was taken.
use crate::ExternalUrl;

/// One row of the Exif panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerPhotoField {
    pub label: String,
    pub value: String,
}

/// Formatted photo details of the shown image. The viewer worker builds them from the
/// image provider's EXIF values; they are plain display text.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerPhotoDetails {
    /// The present fields in display order; never empty.
    pub fields: Vec<ViewerPhotoField>,
    /// The Exif button's tooltip, one line each, most important first: when the photo
    /// was taken, the camera and lens, the exposure, the dimensions and the place. A line
    /// whose fields the image lacks is left out.
    pub summary: Vec<String>,
    /// When the photo was taken, for the image's tooltip ("Taken …").
    pub captured: Option<String>,
    /// Where it was taken: latitude and longitude in WGS 84 degrees.
    pub location: Option<[f64; 2]>,
}

impl ViewerPhotoDetails {
    /// The address that shows the location in Google Maps, for the system's browser.
    pub fn map_url(&self) -> Option<ExternalUrl> {
        let [latitude, longitude] = self.location?;
        map_url(latitude, longitude)
    }
}

/// `https://www.google.com/maps?q=<lat>,<lon>` with six decimals (about 0.1 m), or None
/// for a position outside the valid ranges.
pub fn map_url(latitude: f64, longitude: f64) -> Option<ExternalUrl> {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return None;
    }
    // Six decimals, without a minus sign on a value that rounds to zero.
    let round = |degrees: f64| {
        let rounded = (degrees * 1e6).round() / 1e6;
        if rounded == 0.0 { 0.0 } else { rounded }
    };
    let (latitude, longitude) = (round(latitude), round(longitude));
    ExternalUrl::parse(&format!(
        "https://www.google.com/maps?q={latitude:.6},{longitude:.6}"
    ))
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_address_carries_the_coordinates_with_six_decimals() {
        let url = map_url(-33.856_784_4, 151.215_297).unwrap();
        assert_eq!(
            url.as_str(),
            "https://www.google.com/maps?q=-33.856784,151.215297"
        );
        assert_eq!(
            map_url(0.0, -0.000_000_4).unwrap().as_str(),
            "https://www.google.com/maps?q=0.000000,0.000000"
        );
        for (latitude, longitude) in [(90.5, 0.0), (0.0, -180.5), (f64::NAN, 0.0)] {
            assert!(map_url(latitude, longitude).is_none());
        }
        let details = ViewerPhotoDetails {
            fields: Vec::new(),
            summary: Vec::new(),
            captured: None,
            location: None,
        };
        assert!(details.map_url().is_none());
    }
}
