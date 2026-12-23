# The codecs and formats that Dubplate uses, shared by every platform.
let
  pcm = "pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_s32be,pcm_f32le";
in
{
  base = [
    "--disable-autodetect"
    "--disable-everything"
    "--disable-network"
    "--disable-doc"
    "--disable-debug"
    "--disable-ffplay"
    "--disable-avdevice"
    "--disable-shared"
    "--enable-static"
  ];
  codecs = [
    "--enable-zlib"
    "--enable-libopus"
    "--enable-libmp3lame"
    "--enable-libvorbis"
    "--enable-protocol=file,pipe"
    "--enable-demuxer=aac,aiff,ape,flac,mov,mp3,ogg,wav,wv"
    "--enable-muxer=adts,aiff,data,flac,ipod,mov,mp3,mp4,ogg,opus,pcm_f32le,pcm_s32le,wav"
    "--enable-parser=aac,aac_latm,flac,mpegaudio,opus,vorbis"
    "--enable-decoder=aac,aac_latm,alac,ape,flac,mp3,mp3float,opus,vorbis,wavpack,png,mjpeg,bmp"
    "--enable-decoder=${pcm},pcm_u8,pcm_s8,pcm_f32be,pcm_f64be,pcm_f64le,pcm_alaw,pcm_mulaw"
    "--enable-encoder=${pcm},aac,alac,flac,libopus,libmp3lame,libvorbis"
    "--enable-bsf=aac_adtstoasc,extract_extradata"
    "--enable-filter=aformat,anull,aresample,atrim,asetpts,format,null,trim"
  ];
}
