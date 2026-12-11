//! Audio output through cpal (the default output device), rendering the
//! process-wide [`Mixer`]. Without a device the mixer still works and can be
//! rendered by hand ([`Mixer::render`]), which is what the tests do.

use std::cell::RefCell;
use std::sync::OnceLock;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::mixer::Mixer;
use framework::cast::*;

static MIXER: OnceLock<Mixer> = OnceLock::new();

/// The mixer every player of this process uses.
pub fn mixer() -> &'static Mixer {
    MIXER.get_or_init(Mixer::new)
}

/// What the output stream runs at.
#[derive(Clone, Debug)]
pub struct OutputInfo {
    pub device: String,
    pub channels: u16,
    pub rate: u32,
}

thread_local! {
    static STREAM: RefCell<Option<cpal::Stream>> = const { RefCell::new(None) };
}

/// Opens the default output device and starts rendering the mixer.
pub fn start() -> Result<OutputInfo, String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no output device")?;
    let name = device.to_string();
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let channels = config.channels;
    let rate = config.sample_rate;
    let mixer = mixer().clone();
    let err = |e: cpal::Error| eprintln!("sound output error: {e}");
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream::<f32, _, _>(
            config,
            move |out: &mut [f32], _| {
                out.fill(0.0);
                mixer.render(out, channels as usize, rate);
            },
            err,
            None,
        ),
        cpal::SampleFormat::I16 => {
            let mut buf = Vec::<f32>::new();
            device.build_output_stream::<i16, _, _>(
                config,
                move |out: &mut [i16], _| {
                    buf.clear();
                    buf.resize(out.len(), 0.0);
                    mixer.render(&mut buf, channels as usize, rate);
                    for (o, s) in out.iter_mut().zip(buf.iter()) {
                        *o = (s * 32767.0).trunc_sat::<i16>();
                    }
                },
                err,
                None,
            )
        }
        f => return Err(format!("unsupported sample format {f:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    STREAM.with(|s| *s.borrow_mut() = Some(stream));
    Ok(OutputInfo { device: name, channels, rate })
}

/// Stops the output stream of this thread.
pub fn stop() {
    STREAM.with(|s| *s.borrow_mut() = None);
}
