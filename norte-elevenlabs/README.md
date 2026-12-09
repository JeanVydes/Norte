# ElevenLabs-compatible audio

Sound effects and music composition are separate native requests. The adapter sends sound-effect duration in seconds and music length in milliseconds, and returns bounded audio bytes with an explicit media type.

The host supplies the deployment and model; the preset configures origin, credential header and routes. This surface does not synthesize composition plans, poll background jobs or manufacture token usage from audio duration.

**Implementation and evidence:** [Audio encoder and client](src/lib.rs), [recorded sound/music exchanges](tests/audio.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
