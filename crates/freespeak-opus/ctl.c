/* opus_encoder_ctl / opus_decoder_ctl are variadic. A fixed-arity Rust
   extern "C" declaration uses the wrong calling convention on
   aarch64-apple-darwin (and some other ABIs), which shows up at runtime
   as OPUS_BAD_ARG ("invalid argument"). Call through these wrappers. */
#include "opus.h"

int freespeak_opus_encoder_ctl_int(OpusEncoder *st, int request, int value) {
    return opus_encoder_ctl(st, request, value);
}

int freespeak_opus_decoder_ctl_int(OpusDecoder *st, int request, int value) {
    return opus_decoder_ctl(st, request, value);
}
