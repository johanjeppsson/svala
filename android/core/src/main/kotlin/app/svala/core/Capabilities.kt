package app.svala.core

import android.media.MediaCodecInfo.CodecProfileLevel
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build

/**
 * What this device can decode, for the server's playback plan. Asks the platform's codec list,
 * so a TV that handles HEVC 10-bit or AC-3 gets it played directly instead of converted.
 */
object DeviceCapabilities {
    fun detect(appName: String): ClientCapabilities {
        val decoders = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter { !it.isEncoder }
        fun profiles(mime: String) = decoders
            .filter { info -> info.supportedTypes.any { it.equals(mime, ignoreCase = true) } }
            .flatMap { info -> info.getCapabilitiesForType(mime).profileLevels.map { it.profile } }
        fun has(mime: String) = decoders.any { info -> info.supportedTypes.any { it.equals(mime, ignoreCase = true) } }

        val video = buildList {
            if (has(MediaFormat.MIMETYPE_VIDEO_AVC)) {
                add("h264")
                if (CodecProfileLevel.AVCProfileHigh10 in profiles(MediaFormat.MIMETYPE_VIDEO_AVC)) add("h264_10bit")
            }
            if (has(MediaFormat.MIMETYPE_VIDEO_HEVC)) {
                add("hevc")
                if (CodecProfileLevel.HEVCProfileMain10 in profiles(MediaFormat.MIMETYPE_VIDEO_HEVC)) add("hevc_10bit")
            }
            if (has(MediaFormat.MIMETYPE_VIDEO_VP9)) add("vp9")
            if (Build.VERSION.SDK_INT >= 29 && has(MediaFormat.MIMETYPE_VIDEO_AV1)) {
                add("av1")
                if (CodecProfileLevel.AV1ProfileMain10 in profiles(MediaFormat.MIMETYPE_VIDEO_AV1)) add("av1_10bit")
            }
            if (has(MediaFormat.MIMETYPE_VIDEO_MPEG4)) add("mpeg4")
        }
        val audio = buildList {
            // ExoPlayer decodes these itself or via the platform on every device.
            addAll(listOf("aac", "mp3"))
            if (has(MediaFormat.MIMETYPE_AUDIO_OPUS)) add("opus")
            if (has(MediaFormat.MIMETYPE_AUDIO_FLAC)) add("flac")
            if (has(MediaFormat.MIMETYPE_AUDIO_VORBIS)) add("vorbis")
            if (has(MediaFormat.MIMETYPE_AUDIO_AC3)) add("ac3")
            if (has(MediaFormat.MIMETYPE_AUDIO_EAC3)) add("eac3")
            if (has("audio/vnd.dts")) add("dts")
            if (has("audio/true-hd")) add("truehd")
        }
        return ClientCapabilities(
            name = appName,
            // What ExoPlayer can read. AVI isn't among them.
            containers = listOf("mp4", "mov", "mkv", "webm", "mpegts"),
            videoCodecs = video,
            audioCodecs = audio,
            audioTrackSwitching = true,
        )
    }
}
