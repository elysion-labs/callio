package dev.elysionlabs.callio;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.ActivityManager;
import android.app.KeyguardManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.provider.Settings;

/**
 * Keeps a call and its microphone running in the background, with a notification to mute and leave.
 *
 * <p>It pauses the call for a phone call, and keeps the processor and the Wi-Fi awake while the
 * screen is off. It never asks for the audio focus, so that other apps play on beside the call.
 *
 * <p>While the user plays the sound of the phone to the room, it holds the system's permission for
 * that, a media projection.
 *
 * <p>A media session puts the call among the system's media controls.
 *
 * <p>It tells the app what the user and the system want through the {@link #ACTION} broadcast.
 */
public final class CallService extends Service {
    /** Broadcast with an {@link #EVENT} extra: "mute", "leave", "hold", "resume", "state", "shared", "refused" or "unshared". */
    static final String ACTION = "dev.elysionlabs.callio.CALL";

    static final String EVENT = "event";
    private static final String CHANNEL = "call";
    private static final int NOTIFICATION = 1;
    private static final long MODE_CHECK_MILLIS = 1000;

    private MediaSession session;
    private Bitmap art;
    private PowerManager.WakeLock processor;
    private WifiManager.WifiLock wifi;

    /** Android 12 and later. */
    private Object modes;

    /** Checks the mode before Android 12. */
    private final Handler timer = new Handler(Looper.getMainLooper());

    /** Gives what other apps play, while the user shares it. */
    private static volatile MediaProjection projection;

    /** Notices that the screen, the lock or power saving changed. */
    private final BroadcastReceiver changes =
            new BroadcastReceiver() {
                @Override
                public void onReceive(Context context, Intent intent) {
                    sendBroadcast(event("state"));
                }
            };

    /** What the notification shows. */
    private Intent shown;

    private boolean phoneCall;
    private boolean held;
    private long since;

    /** The same moment on the clock that media positions use. */
    private long started;

    /** Starts the service or updates its notification. The app must be visible at the start. */
    public static void show(
            Context context,
            String title,
            String text,
            String mute,
            String leave,
            boolean muted) {
        context.startService(
                new Intent(context, CallService.class)
                        .putExtra("title", title)
                        .putExtra("text", text)
                        .putExtra("mute", mute)
                        .putExtra("leave", leave)
                        .putExtra("muted", muted));
    }

    public static void stop(Context context) {
        context.stopService(new Intent(context, CallService.class));
    }

    /** The system's dialog that asks whether the app may take what others play. From Android 10. */
    public static Intent askToShare(Context context) {
        return context.getSystemService(MediaProjectionManager.class).createScreenCaptureIntent();
    }

    /** Uses what the user answered in that dialog. "shared" or "refused" follows. */
    public static void share(Context context, int code, Intent answer) {
        context.startService(
                new Intent(context, CallService.class)
                        .putExtra("code", code)
                        .putExtra("answer", answer));
    }

    /** Gives the permission back. */
    public static void unshare(Context context) {
        context.startService(new Intent(context, CallService.class).putExtra("unshare", true));
    }

    /** The permission, or null. */
    public static MediaProjection projection() {
        return projection;
    }

    @Override
    public void onCreate() {
        since = System.currentTimeMillis();
        started = SystemClock.elapsedRealtime();
        NotificationChannel channel =
                new NotificationChannel(CHANNEL, "通话", NotificationManager.IMPORTANCE_LOW);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        openSession();
        stayAwake();
        IntentFilter system = new IntentFilter(Intent.ACTION_SCREEN_ON);
        system.addAction(Intent.ACTION_SCREEN_OFF);
        system.addAction(Intent.ACTION_USER_PRESENT);
        system.addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED);
        // Only the system can send these.
        registerReceiver(changes, system);
        AudioManager audio = getSystemService(AudioManager.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            AudioManager.OnModeChangedListener listener =
                    mode -> {
                        phoneCall = mode == AudioManager.MODE_IN_CALL;
                        holdOrResume();
                    };
            audio.addOnModeChangedListener(getMainExecutor(), listener);
            modes = listener;
            phoneCall = audio.getMode() == AudioManager.MODE_IN_CALL;
            holdOrResume();
        } else {
            checkMode();
        }
    }

    private void checkMode() {
        phoneCall = getSystemService(AudioManager.class).getMode() == AudioManager.MODE_IN_CALL;
        holdOrResume();
        timer.postDelayed(this::checkMode, MODE_CHECK_MILLIS);
    }

    private void openSession() {
        art = BitmapFactory.decodeResource(getResources(), drawable("callio_art"));
        session = new MediaSession(this, "call");
        session.setSessionActivity(open());
        session.setCallback(
                new MediaSession.Callback() {
                    @Override
                    public void onCustomAction(String name, Bundle extras) {
                        sendBroadcast(event(name));
                    }
                });
        session.setActive(true);
    }

    /**
     * Describes the call to the media controls. It always plays: the system takes away what is
     * paused for long, and a play button would not say that it is about the microphone.
     */
    private void describe(String title, String text, String mute, String leave, int muteIcon) {
        session.setMetadata(
                new MediaMetadata.Builder()
                        .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                        .putString(MediaMetadata.METADATA_KEY_ARTIST, text)
                        .putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, art)
                        // No end, so there is no bar to drag.
                        .putLong(MediaMetadata.METADATA_KEY_DURATION, -1)
                        .build());
        long now = SystemClock.elapsedRealtime();
        session.setPlaybackState(
                new PlaybackState.Builder()
                        .setState(PlaybackState.STATE_PLAYING, now - started, 1, now)
                        .addCustomAction("mute", mute, muteIcon)
                        .addCustomAction("leave", leave, drawable("callio_leave"))
                        .build());
    }

    /** The app has no R class: NSH packages the resources. */
    @SuppressLint("DiscouragedApi")
    private int drawable(String name) {
        return getResources().getIdentifier(name, "drawable", getPackageName());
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
        if (held != phoneCall) {
            held = phoneCall;
            sendBroadcast(event(held ? "hold" : "resume"));
        }
    }

    @Override
    @SuppressWarnings("deprecation") // The newer way to get the answer needs Android 13.
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent.hasExtra("title")) {
            shown = intent;
        }
        if (shown == null) {
            // The call ended meanwhile. The app may wait for an answer.
            if (intent.hasExtra("answer")) {
                sendBroadcast(event("refused"));
            }
            stopSelf();
            return START_NOT_STICKY;
        }
        Intent answer = intent.getParcelableExtra("answer");
        if (answer != null) {
            // The system gives the projection only to a service that already shows.
            show(shown, true);
            takeSound(intent.getIntExtra("code", 0), answer);
            return START_NOT_STICKY;
        }
        if (intent.getBooleanExtra("unshare", false)) {
            endSound();
        }
        show(shown, projection != null);
        return START_NOT_STICKY;
    }

    private void takeSound(int code, Intent answer) {
        MediaProjection before = projection;
        if (before != null) {
            // Silently: the answer below tells the app.
            projection = null;
            before.stop();
        }
        MediaProjection given =
                getSystemService(MediaProjectionManager.class).getMediaProjection(code, answer);
        if (given == null) {
            show(shown, false);
            sendBroadcast(event("refused"));
            return;
        }
        given.registerCallback(
                new MediaProjection.Callback() {
                    @Override
                    public void onStop() {
                        // The user took it back, or the screen was locked.
                        if (projection == given) {
                            endSound();
                            show(shown, false);
                        }
                    }
                },
                timer);
        projection = given;
        sendBroadcast(event("shared"));
    }

    private void endSound() {
        MediaProjection held = projection;
        if (held != null) {
            projection = null;
            held.stop();
            sendBroadcast(event("unshared"));
        }
    }

    private void show(Intent intent, boolean shares) {
        String title = intent.getStringExtra("title");
        String text = intent.getStringExtra("text");
        String mute = intent.getStringExtra("mute");
        String leave = intent.getStringExtra("leave");
        // What the button does, as its label says.
        int muteIcon =
                drawable(intent.getBooleanExtra("muted", false) ? "callio_mic" : "callio_mic_off");
        describe(title, text, mute, leave, muteIcon);
        Notification.Builder builder =
                new Notification.Builder(this, CHANNEL)
                        .setSmallIcon(drawable("callio_mic"))
                        .setLargeIcon(art)
                        .setContentTitle(title)
                        .setContentText(text)
                        .setCategory(Notification.CATEGORY_TRANSPORT)
                        .setOngoing(true)
                        // Android 14 lets the user swipe it away. Then it comes back.
                        .setDeleteIntent(again(intent))
                        .setWhen(since)
                        .setUsesChronometer(true)
                        .setContentIntent(open())
                        .addAction(action("mute", 1, mute, muteIcon))
                        .addAction(action("leave", 2, leave, drawable("callio_leave")))
                        .setStyle(
                                new Notification.MediaStyle()
                                        .setMediaSession(session.getSessionToken())
                                        .setShowActionsInCompactView(0, 1));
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
            if (shares) {
                types |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION;
            }
            startForeground(NOTIFICATION, notification, types);
        } else {
            startForeground(NOTIFICATION, notification);
        }
    }

    @Override
    public void onTaskRemoved(Intent root) {
        sendBroadcast(event("leave"));
        stopSelf();
    }

    @Override
    public void onDestroy() {
        endSound();
        unregisterReceiver(changes);
        session.release();
        AudioManager audio = getSystemService(AudioManager.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            audio.removeOnModeChangedListener((AudioManager.OnModeChangedListener) modes);
        }
        timer.removeCallbacksAndMessages(null);
        wifi.release();
        processor.release();
        // The next call starts with the devices.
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

    /**
     * What may slow a call down, for the log. Nothing here tells who or where the user is: the
     * Wi-Fi's name and address stay out.
     */
    @SuppressWarnings("deprecation") // The newer way does not see the Wi-Fi under a VPN.
    public static String state(Context context) {
        PowerManager power = context.getSystemService(PowerManager.class);
        KeyguardManager keyguard = context.getSystemService(KeyguardManager.class);
        BatteryManager battery = context.getSystemService(BatteryManager.class);
        ConnectivityManager networks = context.getSystemService(ConnectivityManager.class);
        StringBuilder state = new StringBuilder();
        state.append("screen=").append(power.isInteractive() ? "on" : "off");
        state.append(" locked=").append(keyguard.isKeyguardLocked());
        state.append(" power_save=").append(power.isPowerSaveMode());
        state.append(" unrestricted=").append(unrestricted(context));
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            ActivityManager apps = context.getSystemService(ActivityManager.class);
            state.append(" restricted=").append(apps.isBackgroundRestricted());
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            // From 0, cool, to 6, about to turn off.
            state.append(" heat=").append(power.getCurrentThermalStatus());
        }
        state.append(" battery=")
                .append(battery.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY));
        state.append("% charging=").append(battery.isCharging());
        NetworkCapabilities network = networks.getNetworkCapabilities(networks.getActiveNetwork());
        boolean vpn = network != null && network.hasTransport(NetworkCapabilities.TRANSPORT_VPN);
        state.append(" vpn=").append(vpn);
        WifiInfo wifi =
                context.getApplicationContext()
                        .getSystemService(WifiManager.class)
                        .getConnectionInfo();
        if (wifi != null && wifi.getLinkSpeed() > 0) {
            state.append(" wifi=").append(wifi.getFrequency()).append("MHz,");
            state.append(wifi.getRssi()).append("dBm,");
            state.append(wifi.getLinkSpeed()).append("Mbps");
        }
        return state.toString();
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

    private Notification.Action action(String name, int code, String label, int icon) {
        PendingIntent intent =
                PendingIntent.getBroadcast(
                        this,
                        code,
                        event(name),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Action.Builder(Icon.createWithResource(this, icon), label, intent)
                .build();
    }

    private PendingIntent open() {
        Intent intent = getPackageManager().getLaunchIntentForPackage(getPackageName());
        return PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE);
    }
}
