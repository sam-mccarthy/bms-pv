use crate::bms_preview::Args;
use crate::bms_preview::errors::*;
use crate::bms_preview::stereo_audio::Probe;
use crate::bms_preview::stereo_audio::StereoAudio;

use bms_rs::bms::model::Bms;
use bms_rs::bms::prelude::KeyLayoutBeat;
use bms_rs::bms::{default_config, parse_bms};
use bms_rs::bmson::Bmson;
use bms_rs::chart::event::BmsEvent::{BgmVolumeChange, KeyVolumeChange};
use bms_rs::chart::event::ChartEvent;
use bms_rs::chart::process::Process;
use bms_rs::chart::process::WavId;
use chardetng::EncodingDetector;
use itertools::Itertools;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Renderer {
    bms: Bms,
    base_path: PathBuf,
}

pub struct AudioEvent {
    time: f64,
    volume: f64,
}

impl Renderer {
    /// Process a BMS file, outputting an audio preview file.
    pub fn process_bms_file(&self, args: &Args) -> Result<(), RendererError> {
        // Handle origin rendering appropriately for testing purposes
        let base_path = if !args.render_to_origin {
            &self.base_path
        } else {
            &PathBuf::new()
        };

        let preview_path = base_path.join(&args.preview_file);
        // If the BMS file has a preview set, then that'll be played by default, regardless of if we generate a preview.
        if let Some(_) = self.bms.music_info.preview_music {
            return Ok(());
        }
        // If we don't allow overwrites, and a preview already exists by the same name, we'll skip.
        if !args.overwrite && preview_path.exists() {
            return Ok(());
        }

        let chart = Process::<KeyLayoutBeat>::process(&self.bms)?;
        let approx_length = chart
            .events()
            .as_events()
            .last()
            .and_then(|event| Some(event.activate_time.as_secs_f64()))
            .ok_or(RendererError::BMSLastNoteError())?;

        // Get the desired start and end of the preview.
        // If start / end percentages are passed, then we'll set the start and end according to song length.
        let mut start = args.start;
        let mut end = args.end;
        if let (Some(start_p), Some(end_p)) = (args.start_p, args.end_p) {
            start = (start_p / 100.0) * approx_length;
            end = (end_p / 100.0) * approx_length;
        }

        // If the start and end aren't ordered, we'll swap them around.
        if start > end {
            let tmp = start;
            start = end;
            end = tmp;
        }

        let mut bgm_volume = 1.0;
        let mut key_volume = 1.0;

        let mut audio_events: HashMap<WavId, Vec<AudioEvent>> = HashMap::new();

        // Create a new stereo buffer for our preview.
        let mut render = StereoAudio::new(0.0, 1);

        chart.events().as_events().iter().for_each(|event| {
            let volume;
            let wav;

            match &event.event {
                ChartEvent::Note { wav_id, .. } => {
                    if let Some(id) = wav_id {
                        volume = key_volume;
                        wav = id;
                    } else {
                        return;
                    }
                }
                ChartEvent::Bgm { wav_id } => {
                    if let Some(id) = wav_id {
                        volume = bgm_volume;
                        wav = id;
                    } else {
                        return;
                    }
                }
                ChartEvent::Bms(bms_event) => match bms_event {
                    BgmVolumeChange { volume } => {
                        bgm_volume = *volume as f64 / 255.0;
                        return;
                    }
                    KeyVolumeChange { volume } => {
                        key_volume = *volume as f64 / 255.0;
                        return;
                    }
                    _ => return,
                },
                _ => return,
            };
            
            let time = event.activate_time.as_secs_f64();

            if time > end {
                return;
            }

            let event = AudioEvent { time, volume };
            
            if let Some(events_vec) = audio_events.get_mut(wav) {
                events_vec.push(event);
            } else {
                audio_events.insert(*wav, vec![event]);
            }
        });

        for (wav, events_vec) in audio_events {
            let Some(name) = chart.audio_files().get(&wav) else {
                continue
            };
            let path = self.base_path.join(name);
            
            let mut probe = Probe::new(path)?;
            let length = probe.get_length().ok_or(AudioError::AudioDetailsError())?;

            if render.sample_rate == 1 {
                let sample_rate = args.sample_rate.or_else(||{
                    probe
                        .track
                        .codec_params
                        .as_ref()?
                        .audio()
                        .as_ref()?
                        .sample_rate
                        .clone()
                }).ok_or(AudioError::AudioDetailsError())?;

                render = StereoAudio::new(end - start, sample_rate);
            }

            let mut audio_opt: Option<StereoAudio> = None;
            let mut sorted_events = events_vec
                .iter()
                .sorted_by(|a, b| {
                    a.time.total_cmp(&b.time)
                })
                .peekable();
                
            while let Some(event) = sorted_events.next() {
                if event.time + length < start {
                    continue;
                }
                
                if audio_opt.is_none() {
                    audio_opt = StereoAudio::load(&mut probe).ok();
                }

                let len = sorted_events
                    .peek()
                    .map_or(length, |next_event| next_event.time - event.time);
                
                if let Some(audio) = &audio_opt {
                    render.add(&audio, event.time - start, event.volume as f32, len)?;
                };
            }
        }
        
        // Fade the start and end, set the volume, and output the final preview audio.
        render.fade(args.fade_in, args.fade_out);
        render.attenuate(args.volume / 100.0);
        render.limit();
        render.encode(preview_path, args.mono_audio)?;

        Ok(())
    }

    /// Decode a string.
    fn decode(bytes: &Vec<u8>) -> Result<String, RendererError> {
        // Create a new detector and feed it the byte sequence
        let mut detector = EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
        detector.feed(&bytes, true);

        // Guess the encoding and decode it
        let encoding = detector.guess(None, chardetng::Utf8Detection::Allow);
        let (source, _, failure) = encoding.decode(bytes);

        if !failure {
            return Ok(source.to_string());
        }

        return Err(RendererError::BMSDecodingError());
    }

    /// Create a new renderer, parsing the BMS file.
    pub fn new(bms_path: impl AsRef<Path>) -> Result<Self, RendererError> {
        // Convert the AsRef into an actual path, and get its string for potential error
        let path_ref = bms_path.as_ref();
        let extension = path_ref.extension().ok_or(RendererError::BMSPathError())?;

        // Read the BMS file and find its encoding.
        // Default as SHIFT_JIS seems to work best. UTF-8 default breaks significantly.
        let file_bytes = fs::read(path_ref)?;

        // Decode the file with the proper encoding.
        let source = Renderer::decode(&file_bytes)?;

        // Parse the BMS file.
        // We handle BMSON files separately, and then convert to BMS.
        let bms;
        if extension == "bmson" {
            let bmson = serde_json::from_str::<Bmson>(&source)?;
            bms = Bms::from_bmson(bmson).bms;
        } else {
            bms = parse_bms(&source, default_config()).bms?;
        }

        Ok(Self {
            bms,
            base_path: path_ref.parent().ok_or(RendererError::BMSPathError())?.to_path_buf(),
        })
    }
}
