import { router } from "expo-router";
import { Image, Text, View } from "react-native";
import { Button } from "../../components/atoms/Button";
import heroImage from "../../assets/hero.png";

export function About() {
  return (
    <View
      testID="n_00000000000000000000000004"
      className="theme--dark relative w-[390px] h-[844px] bg-theme-surface overflow-hidden"
    >
      <Text
        testID="n_0000000000000000000000001C"
        className="absolute left-1/2 -translate-x-1/2 top-[40px] w-[200px] h-[36px] font-['Inter'] text-[24px] font-bold leading-[1.5] text-theme-ink"
      >
        About Fanta
      </Text>
      <Button
        testID="n_0000000000000000000000001D"
        label="Back"
        className="absolute left-[24px] top-[120px]"
        onPress={() => router.push("/")}
      />
      <Image
        testID="n_0000000000000000000000001E"
        source={heroImage}
        resizeMode="cover"
        role="img"
        aria-label="Hero"
        className="absolute left-[24px] right-[24px] top-[200px] w-[342px] h-[200px]"
      />
      <View
        testID="n_0000000000000000000000001F"
        className="absolute left-[24px] bottom-[304px] w-[342px] h-[120px] rounded-tl-[16px] rounded-tr-[16px]"
        style={{ backgroundImage: "linear-gradient(90deg, #2563EB 0%, #9333EA 100%)" }}
      />
    </View>
  );
}
