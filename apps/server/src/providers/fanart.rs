//! Artists' pictures from fanart.tv (<https://fanart.tv>), by the artist's
//! MusicBrainz id, with the key an administrator gets there for free.
//! MusicBrainz has no pictures of artists.

use std::time::Duration;

use serde::Deserialize;

use super::{Api, ProviderError, Throttle, loose_id, nullable, text};

pub const API: &str = "https://webservice.fanart.tv/v3";

/// An artist's picture and background, either missing.
#[derive(Debug, Default, PartialEq)]
pub struct ArtistPictures {
    pub picture: Option<String>,
    pub background: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Artist {
    #[serde(deserialize_with = "nullable")]
    artistthumb: Vec<Image>,
    #[serde(deserialize_with = "nullable")]
    artistbackground: Vec<Image>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Image {
    url: String,
    /// A count, sent as text.
    #[serde(deserialize_with = "loose_id")]
    likes: Option<i64>,
}

pub struct Fanart {
    api: Api,
    base: String,
}

impl Fanart {
    pub fn new(http: reqwest::Client, base: &str) -> Self {
        Self {
            api: Api::new(http, "fanart.tv", Throttle::new(10, Duration::from_secs(1))),
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The pictures of the artist with MusicBrainz id `mbid`.
    pub async fn artist(&self, mbid: &str, key: &str) -> Result<ArtistPictures, ProviderError> {
        // An administrator's personal key is a client key, which fanart.tv
        // takes on its own (project keys are for applications' developers).
        // It goes in a header, not the address, which errors may show.
        let request = self.api.http.get(format!("{}/music/{mbid}", self.base)).header("client-key", key);
        let artist: Artist = self.api.json(request).await?;
        Ok(ArtistPictures {
            picture: most_liked(&artist.artistthumb),
            background: most_liked(&artist.artistbackground),
        })
    }

    /// Whether fanart.tv takes `key`: the pictures of an artist it has.
    pub async fn check(&self, key: &str) -> Result<(), ProviderError> {
        // Daft Punk, whom fanart.tv has pictures of.
        self.artist("056e4f3e-d505-4dad-8ec1-d04f521cbb56", key).await.map(|_| ())
    }
}

/// The picture fanart.tv's visitors liked most; the first of those liked as much.
fn most_liked(images: &[Image]) -> Option<String> {
    let mut best: Option<(String, i64)> = None;
    for image in images {
        let Some(url) = text(Some(&image.url)) else { continue };
        let likes = image.likes.unwrap_or(0);
        if best.as_ref().is_none_or(|(_, most)| likes > *most) {
            best = Some((url, likes));
        }
    }
    best.map(|(url, _)| url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_liked_picture_is_chosen() {
        let answer: Artist = serde_json::from_str(
            r#"{"name": "Band", "artistthumb": [
                {"id": "1", "url": "https://assets.fanart.tv/a.jpg", "likes": "2"},
                {"id": "2", "url": "https://assets.fanart.tv/b.jpg", "likes": "7"},
                {"id": "3", "url": "https://assets.fanart.tv/c.jpg", "likes": 7},
                {"id": "4", "url": " ", "likes": "40"}],
               "artistbackground": null}"#,
        )
        .unwrap();
        assert_eq!(most_liked(&answer.artistthumb).as_deref(), Some("https://assets.fanart.tv/b.jpg"));
        assert_eq!(most_liked(&answer.artistbackground), None);
    }
}
