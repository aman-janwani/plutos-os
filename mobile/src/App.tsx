import React, { useEffect, useState } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { App as Plutos, rnDeps } from "./state/app";
import { Crash } from "./ui/Crash";
import { Root } from "./ui/Root";

export default function App(): React.JSX.Element {
  const [app] = useState(() => new Plutos(rnDeps()));
  useEffect(() => {
    app.init();
    return () => app.dispose();
  }, [app]);
  return (
    <SafeAreaProvider>
      <Crash>
        <Root app={app} />
      </Crash>
    </SafeAreaProvider>
  );
}
