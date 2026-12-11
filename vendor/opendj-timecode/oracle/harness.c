/*
 * Runs xwax's timecoder (from Mixxx's lib/xwax) over raw audio and prints
 * what it decodes, to check opendj-timecode against. See README.md.
 *
 * Usage: harness <format> <sample rate> <phono 0|1> <alpha-beta 0|1> <lut dir>
 * Reads interleaved stereo signed 16-bit native-endian frames on stdin and
 * prints, every 64 frames: frame, position in ms (or -1), age, pitch.
 */

#include <stdio.h>
#include <stdlib.h>

#include "timecoder.h"

#define EVERY 64

int main(int argc, char *argv[])
{
    if (argc != 6) {
        fprintf(stderr, "usage: %s format rate phono alpha-beta lut-dir\n", argv[0]);
        return 2;
    }

    struct timecode_def *def = timecoder_find_definition(argv[1], argv[5]);
    if (!def) {
        fprintf(stderr, "unknown timecode %s\n", argv[1]);
        return 2;
    }

    struct timecoder *tc = calloc(1, sizeof(*tc));
    timecoder_init(tc, def, 1.0, atoi(argv[2]), atoi(argv[3]), atoi(argv[4]));

    signed short frame[2];
    long n = 0;
    while (fread(frame, sizeof(frame), 1, stdin) == 1) {
        timecoder_submit(tc, frame, 1);
        n++;
        if (n % EVERY == 0) {
            double when = 0.0;
            int pos = timecoder_get_position(tc, &when);
            printf("%ld %d %.17g %.17g\n", n, pos, pos < 0 ? 0.0 : when,
                   timecoder_get_pitch(tc));
        }
    }

    timecoder_clear(tc);
    free(tc);
    return 0;
}
