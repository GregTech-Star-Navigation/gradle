package fixture.app;

import fixture.api.Api;
import fixture.helper.Helper;

public final class App {
    private App() {}

    public static String value() {
        return Api.value() + Helper.value();
    }
}
