import { router } from "expo-router";
import { Text, View } from "react-native";
import { Badge } from "../../components/atoms/Badge";
import { Button } from "../../components/atoms/Button";
import { Check } from "../../components/atoms/Check";
import { Icon } from "../../components/atoms/Icon";
import { Card } from "../../components/molecules/Card";
import { Header } from "../../components/organisms/Header";

export function Home() {
  return (
    <View
      testID="n_00000000000000000000000003"
      className="relative flex-col gap-y-[16px] p-[24px] items-start w-[390px] h-[844px] bg-theme-surface overflow-hidden"
    >
      <Header testID="n_00000000000000000000000015" className="shrink-0 self-stretch w-auto" />
      <Card
        testID="n_00000000000000000000000016"
        title="Welcome"
        glyph={<Check />}
        className="shrink-0 self-stretch w-auto"
      />
      <View
        testID="n_00000000000000000000000017"
        className="flex-col gap-y-[12px] p-[15px] items-start shrink-0 self-stretch h-fit bg-theme-surface border-[1px] border-[#E5E7EB] rounded-[12px] shadow-[0px_4px_12px_0px_rgba(0,_0,_0,_0.122)] overflow-hidden"
      >
        <Icon testID="n_0000000000000000000000000K" className="shrink-0" />
        <Text
          testID="n_0000000000000000000000000M"
          className="shrink-0 self-stretch h-fit font-['Inter'] text-[18px] font-bold leading-[1.5] text-theme-ink"
        >
          Card title
        </Text>
        <Text
          testID="n_0000000000000000000000000N"
          className="shrink-0 self-stretch h-fit font-['Inter'] text-[14px] font-normal leading-[1.5] text-[#4B5563]"
        >
          Limited offer
        </Text>
        <Button testID="n_0000000000000000000000000P" label="Open" className="shrink-0" />
      </View>
      <Button
        testID="n_00000000000000000000000018"
        size="Large"
        label="Get started"
        className="shrink-0"
        onPress={() => router.push("/about")}
      />
      <Text
        testID="n_00000000000000000000000019"
        className="shrink-0 self-stretch h-fit opacity-theme-muted font-['Inter'] text-[12px] font-normal leading-[1.5] text-[#9CA3AF]"
      >
        Terms apply.
      </Text>
      <Icon testID="n_0000000000000000000000001A" className="shrink-0 w-[16px] h-[16px]" />
      <Badge
        testID="n_0000000000000000000000001B"
        kind="Warning"
        className="absolute right-[24px] top-[24px]"
      />
    </View>
  );
}
