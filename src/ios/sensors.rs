//! Motion sensors behind UserInputService. Not wired to Core Motion yet:
//! the device reports none, so games see AccelerometerEnabled /
//! GyroscopeEnabled false (as on a desktop).

pub use rustudio_engine::device_sensors::Reading;

pub fn source() -> rustudio_engine::device_sensors::Source {
    rustudio_engine::device_sensors::Source {
        available: || {
            let a = available();
            (a.accelerometer, a.gyroscope)
        },
        set_enabled,
        latest,
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Available {
    pub accelerometer: bool,
    pub gyroscope: bool,
}

pub fn available() -> Available {
    Available::default()
}

pub fn set_enabled(_accelerometer: bool, _gyroscope: bool) {}

pub fn set_backgrounded(_bg: bool) {}

pub fn latest() -> Reading {
    Reading::default()
}
