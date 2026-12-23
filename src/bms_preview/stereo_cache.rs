use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::bms_preview::errors::AudioError;
use crate::bms_preview::stereo_audio::{Probe, StereoAudio};

#[derive(Default)]
pub struct StereoCache {
    probe_cache: HashMap<PathBuf, Probe>,
    audio_cache: HashMap<PathBuf, StereoAudio>,
}

impl<'a> StereoCache {
    pub fn new() -> Self {
        return StereoCache::default();
    }

    pub fn get_sample_rate(self: &mut Self, path: &Path) -> Result<u32, AudioError> {
        if !self.probe_cache.contains_key(path) {
            self.probe_cache
                .insert(path.to_path_buf(), Probe::new(&path)?);
        }

        if let Some(probe) = self.probe_cache.get(path) {
            let codec_params = probe
                .track
                .codec_params
                .as_ref()
                .ok_or(AudioError::AudioDetailsError())?;
            let audio_params = codec_params
                .audio()
                .ok_or(AudioError::AudioDetailsError())?;
            audio_params
                .sample_rate
                .ok_or(AudioError::AudioDetailsError())
        } else {
            Err(AudioError::ProbeMissingError())
        }
    }

    pub fn get_length(self: &mut Self, path: &Path) -> Result<f64, AudioError> {
        if !self.probe_cache.contains_key(path) {
            self.probe_cache
                .insert(path.to_path_buf(), Probe::new(&path)?);
        }

        if let Some(probe) = self.probe_cache.get(path) {
            probe.get_length().ok_or(AudioError::AudioDetailsError())
        } else {
            Err(AudioError::ProbeMissingError())
        }
    }

    pub fn get(self: &mut Self, path: &Path) -> Result<&StereoAudio, AudioError> {
        if !self.audio_cache.contains_key(path) {
            let probe = Probe::new(&path)?;
            let audio = StereoAudio::load(probe)?;
            self.audio_cache.insert(path.to_path_buf(), audio);
        }

        if let Some(audio) = self.audio_cache.get(path) {
            Ok(audio)
        } else {
            Err(AudioError::AudioCacheError())
        }
    }
}
