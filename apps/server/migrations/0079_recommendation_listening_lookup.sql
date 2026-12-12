CREATE INDEX playback_attempts_recommendation_familiarity
    ON playback_attempts (user_id, recording_id)
    WHERE qualified = 1 AND terminal IS NOT 'skip';
