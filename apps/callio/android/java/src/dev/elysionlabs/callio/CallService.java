package dev.elysionlabs.callio;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;
import android.os.IBinder;

/**
 * Keeps a call and its microphone running in the background, with a notification to mute and leave.
 *
 * <p>It tells the app what the user and the system want through the {@link #ACTION} broadcast.
 */
public final class CallService extends Service implements AudioManager.OnAudioFocusChangeListener {
    /** Broadcast with an {@link #EVENT} extra: "mute", "leave", "hold" or "resume". */
    static final String ACTION = "dev.elysionlabs.callio.CALL";

    static final String EVENT = "event";
    private static final String CHANNEL = "call";
    private static final int NOTIFICATION = 1;

    private AudioFocusRequest focus;
    private long since;

    /** Starts the service or updates its notification. The app must be visible at the start. */
    public static void show(Context context, String title, String text, String mute, String leave) {
        context.startService(
                new Intent(context, CallService.class)
                        .putExtra("title", title)
                        .putExtra("text", text)
                        .putExtra("mute", mute)
                        .putExtra("leave", leave));
    }

    public static void stop(Context context) {
        context.stopService(new Intent(context, CallService.class));
    }

    @Override
    public void onCreate() {
        since = System.currentTimeMillis();
        NotificationChannel channel =
                new NotificationChannel(CHANNEL, "通话", NotificationManager.IMPORTANCE_LOW);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        // A phone call takes the focus for a while. Then the microphone must be free.
        focus =
                new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                        .setAudioAttributes(
                                new AudioAttributes.Builder()
                                        .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                                        .build())
                        .setOnAudioFocusChangeListener(this)
                        .build();
        getSystemService(AudioManager.class).requestAudioFocus(focus);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        Notification notification =
                new Notification.Builder(this, CHANNEL)
                        .setSmallIcon(android.R.drawable.ic_btn_speak_now)
                        .setContentTitle(intent.getStringExtra("title"))
                        .setContentText(intent.getStringExtra("text"))
                        .setCategory(Notification.CATEGORY_CALL)
                        .setOngoing(true)
                        .setWhen(since)
                        .setUsesChronometer(true)
                        .setContentIntent(open())
                        .addAction(action("mute", 1, intent.getStringExtra("mute")))
                        .addAction(action("leave", 2, intent.getStringExtra("leave")))
                        .build();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // Playback alone is allowed without the microphone permission.
            int types = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                    == PackageManager.PERMISSION_GRANTED) {
                types |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
            }
            startForeground(NOTIFICATION, notification, types);
        } else {
            startForeground(NOTIFICATION, notification);
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onAudioFocusChange(int change) {
        // A permanent loss is another app playing media, which can go on beside the call.
        if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
            sendBroadcast(event("hold"));
        } else if (change == AudioManager.AUDIOFOCUS_GAIN) {
            sendBroadcast(event("resume"));
        }
    }

    @Override
    public void onTaskRemoved(Intent root) {
        sendBroadcast(event("leave"));
        stopSelf();
    }

    @Override
    public void onDestroy() {
        getSystemService(AudioManager.class).abandonAudioFocusRequest(focus);
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private Intent event(String name) {
        return new Intent(ACTION).setPackage(getPackageName()).putExtra(EVENT, name);
    }

    private Notification.Action action(String name, int code, String label) {
        PendingIntent intent =
                PendingIntent.getBroadcast(
                        this,
                        code,
                        event(name),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Action.Builder(null, label, intent).build();
    }

    private PendingIntent open() {
        Intent intent = getPackageManager().getLaunchIntentForPackage(getPackageName());
        return PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE);
    }
}
