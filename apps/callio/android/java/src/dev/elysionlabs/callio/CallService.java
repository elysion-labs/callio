package dev.elysionlabs.callio;

import android.Manifest;
import android.annotation.SuppressLint;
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
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;
import android.provider.Settings;

/**
 * Keeps a call and its microphone running in the background, with a notification to mute and leave.
 *
 * <p>It holds the audio focus, so that other apps pause and the call pauses for a phone call, and
 * keeps the processor and the Wi-Fi awake while the screen is off.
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
    private PowerManager.WakeLock processor;
    private WifiManager.WifiLock wifi;
    /** Android 12 and later. */
    private Object modes;

    /** Another app has the focus for a while. */
    private boolean interrupted;

    private boolean phoneCall;
    private boolean held;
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
        stayAwake();
        AudioManager audio = getSystemService(AudioManager.class);
        // Transient, so that music goes on after the call.
        focus =
                new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                        .setAudioAttributes(
                                new AudioAttributes.Builder()
                                        .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                                        .build())
                        .setAcceptsDelayedFocusGain(true)
                        .setOnAudioFocusChangeListener(this)
                        .build();
        // It is delayed while a phone call runs.
        interrupted =
                audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_DELAYED;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // The focus may be gone when the phone rings, for example to a video.
            AudioManager.OnModeChangedListener listener =
                    mode -> {
                        phoneCall = mode == AudioManager.MODE_IN_CALL;
                        holdOrResume();
                    };
            audio.addOnModeChangedListener(getMainExecutor(), listener);
            modes = listener;
            phoneCall = audio.getMode() == AudioManager.MODE_IN_CALL;
        }
        holdOrResume();
    }

    @SuppressWarnings("deprecation") // The newer Wi-Fi mode works only while the screen is on.
    @SuppressLint("WakelockTimeout") // A call has no longest time. onDestroy releases them.
    private void stayAwake() {
        processor =
                getSystemService(PowerManager.class)
                        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "callio:call");
        processor.acquire();
        wifi =
                getApplicationContext()
                        .getSystemService(WifiManager.class)
                        .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "callio:call");
        wifi.acquire();
    }

    /** Tells the app when the microphone must be free for someone else, and when no longer. */
    private void holdOrResume() {
        boolean hold = interrupted || phoneCall;
        if (held != hold) {
            held = hold;
            sendBroadcast(event(hold ? "hold" : "resume"));
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        Notification.Builder builder =
                new Notification.Builder(this, CHANNEL)
                        .setSmallIcon(android.R.drawable.ic_btn_speak_now)
                        .setContentTitle(intent.getStringExtra("title"))
                        .setContentText(intent.getStringExtra("text"))
                        .setCategory(Notification.CATEGORY_CALL)
                        .setOngoing(true)
                        // Android 14 lets the user swipe it away. Then it comes back.
                        .setDeleteIntent(again(intent))
                        .setWhen(since)
                        .setUsesChronometer(true)
                        .setContentIntent(open())
                        .addAction(action("mute", 1, intent.getStringExtra("mute")))
                        .addAction(action("leave", 2, intent.getStringExtra("leave")));
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // Else it may take ten seconds to show.
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        }
        Notification notification = builder.build();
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
        // One that may duck is a short sound, such as directions.
        if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
            interrupted = true;
        } else if (change == AudioManager.AUDIOFOCUS_GAIN
                || change == AudioManager.AUDIOFOCUS_LOSS) {
            interrupted = false;
        }
        holdOrResume();
    }

    @Override
    public void onTaskRemoved(Intent root) {
        sendBroadcast(event("leave"));
        stopSelf();
    }

    @Override
    public void onDestroy() {
        AudioManager audio = getSystemService(AudioManager.class);
        audio.abandonAudioFocusRequest(focus);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            audio.removeOnModeChangedListener((AudioManager.OnModeChangedListener) modes);
        }
        wifi.release();
        processor.release();
        // The next call starts with the devices.
        interrupted = false;
        phoneCall = false;
        holdOrResume();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    /** Whether the system leaves the app alone in the background. */
    public static boolean unrestricted(Context context) {
        return context.getSystemService(PowerManager.class)
                .isIgnoringBatteryOptimizations(context.getPackageName());
    }

    /** Asks the user to let the app run in the background without limits. */
    @SuppressLint("BatteryLife") // A call is one of the uses that this is meant for.
    public static void askUnrestricted(Context context) {
        context.startActivity(
                new Intent(
                                Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                                Uri.parse("package:" + context.getPackageName()))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }

    private PendingIntent again(Intent shown) {
        return PendingIntent.getForegroundService(
                this,
                0,
                new Intent(shown),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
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
