-- Promote the format, retaining normal quality ordering among all ready FLACs.
ORDER BY CASE WHEN a.container='flac' THEN
             max(CASE WHEN json_valid(a.provenance) THEN coalesce(json_extract(a.provenance,'$.local_file'),0)
                      ELSE 0 END) OVER (PARTITION BY a.container)
             ELSE 0 END DESC,
         CASE WHEN a.codec IN ('flac','alac') OR a.codec LIKE 'pcm_%' THEN 1 ELSE 0 END DESC,
         CASE WHEN a.codec IN ('flac','alac') OR a.codec LIKE 'pcm_%' THEN a.sample_rate ELSE 0 END DESC,
         CASE WHEN (a.codec IN ('flac','alac') OR a.codec LIKE 'pcm_%') AND json_valid(a.provenance)
              THEN coalesce(json_extract(a.provenance,'$.measured_audio.bit_depth'),0) ELSE 0 END DESC,
         CASE
           WHEN a.codec='mp3' THEN CASE WHEN a.bitrate>=256000 THEN 7 WHEN a.bitrate>=192000 THEN 6 WHEN a.bitrate>=160000 THEN 4 WHEN a.bitrate>=128000 THEN 3 WHEN a.bitrate>=96000 THEN 2 WHEN a.bitrate>=64000 THEN 1 ELSE 0 END
           WHEN a.codec='aac' THEN CASE WHEN a.bitrate>=192000 THEN 7 WHEN a.bitrate>=160000 THEN 6 WHEN a.bitrate>=128000 THEN 5 WHEN a.bitrate>=96000 THEN 4 ELSE 0 END
           WHEN a.codec='opus' THEN CASE WHEN a.bitrate>=128000 THEN 7 WHEN a.bitrate>=96000 THEN 5 ELSE 0 END
           WHEN a.codec='vorbis' THEN CASE WHEN a.bitrate>=320000 THEN 7 WHEN a.bitrate>=160000 THEN 6 ELSE 0 END
           ELSE 0 END DESC,
         a.bitrate DESC, a.id, n.id LIMIT 1
