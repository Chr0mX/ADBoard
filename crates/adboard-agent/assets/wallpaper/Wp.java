import java.io.FileInputStream;
import java.io.InputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;

/**
 * Sets the wallpaper as the shell user, which holds SET_WALLPAPER. Run on the phone with app_process by the MCP tool
 * `set_wallpaper`; built into `wp.jar` beside this file by `scripts/build-wallpaper-helper.sh`.
 *
 * <p>Arguments: which screens (1 home, 2 lock, 3 both) and the picture's path. Prints `wallpaper id N` when it is set,
 * otherwise the step it reached and why it stopped, and exits 1.
 */
public class Wp {
    public static void main(String[] args) {
        int status = 1;
        try {
            status = run(Integer.parseInt(args[0]), args[1]);
        } catch (Throwable e) {
            for (Throwable t = e; t != null; t = t.getCause()) System.out.println("failed: " + t);
        }
        System.out.flush();
        System.exit(status);
    }

    static int run(int which, String path) throws Exception {
        Class.forName("android.os.Looper").getMethod("prepareMainLooper").invoke(null);
        Class<?> activityThread = Class.forName("android.app.ActivityThread");
        // Built by hand, as scrcpy does: systemMain() does more than a bare process can take on some phones.
        Constructor<?> constructor = activityThread.getDeclaredConstructor();
        constructor.setAccessible(true);
        Object thread = constructor.newInstance();
        set(activityThread, null, "sCurrentActivityThread", thread);
        set(activityThread, thread, "mSystemThread", true);
        try {
            // Android 12 and newer ask it for the configuration while a context is made.
            Class<?> controller = Class.forName("android.app.ConfigurationController");
            Constructor<?> make = controller.getDeclaredConstructor(Class.forName("android.app.ActivityThreadInternal"));
            make.setAccessible(true);
            set(activityThread, thread, "mConfigurationController", make.newInstance(thread));
        } catch (ClassNotFoundException olderAndroid) {
            // Nothing to fill in.
        }
        System.out.println("step: thread");

        Object system = activityThread.getMethod("getSystemContext").invoke(thread);
        Class<?> context = Class.forName("android.content.Context");
        Object shell = context.getMethod("createPackageContext", String.class, int.class).invoke(system, "com.android.shell", 0);
        // The wallpaper service checks that the named package belongs to the caller, which is the shell user.
        Class<?> contextImpl = Class.forName("android.app.ContextImpl");
        set(contextImpl, shell, "mOpPackageName", "com.android.shell");
        try {
            // Android 12 and newer take the name from here.
            Class<?> builderClass = Class.forName("android.content.AttributionSource$Builder");
            Object builder = builderClass.getConstructor(int.class).newInstance(2000);
            builderClass.getMethod("setPackageName", String.class).invoke(builder, "com.android.shell");
            set(contextImpl, shell, "mAttributionSource", builderClass.getMethod("build").invoke(builder));
        } catch (ClassNotFoundException olderAndroid) {
            // The name above is all there is.
        }
        System.out.println("step: shell context");

        // The public call, so the vendor's own framework code fills in whatever its service takes.
        Class<?> manager = Class.forName("android.app.WallpaperManager");
        Object wallpapers = manager.getMethod("getInstance", context).invoke(null, shell);
        try (FileInputStream in = new FileInputStream(path)) {
            Object id = manager.getMethod("setStream", InputStream.class, Class.forName("android.graphics.Rect"), boolean.class, int.class)
                    .invoke(wallpapers, in, null, true, which);
            System.out.println("wallpaper id " + id);
            return ((Integer) id) > 0 ? 0 : 1;
        }
    }

    static void set(Class<?> owner, Object target, String name, Object value) throws Exception {
        Field field = owner.getDeclaredField(name);
        field.setAccessible(true);
        field.set(target, value);
    }
}
