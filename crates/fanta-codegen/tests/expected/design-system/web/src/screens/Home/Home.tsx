import { navigate } from "../../app/routes";
import { Badge } from "../../components/atoms/Badge";
import { Button } from "../../components/atoms/Button";
import { Check } from "../../components/atoms/Check";
import { Icon } from "../../components/atoms/Icon";
import { Card } from "../../components/molecules/Card";
import { Header } from "../../components/organisms/Header";

export function Home() {
  return (
    <div
      data-fanta-id="n_00000000000000000000000003"
      className="relative flex flex-col gap-y-[16px] p-[24px] items-start w-[390px] h-[844px] bg-theme-surface overflow-hidden"
    >
      <Header
        data-fanta-id="n_00000000000000000000000015"
        className="shrink-0 self-stretch w-auto"
      />
      <Card
        data-fanta-id="n_00000000000000000000000016"
        title="Welcome"
        glyph={<Check />}
        className="shrink-0 self-stretch w-auto"
      />
      <div
        data-fanta-id="n_00000000000000000000000017"
        className="flex flex-col gap-y-[12px] p-[16px] items-start shrink-0 self-stretch h-fit bg-theme-surface rounded-[12px] shadow-[inset_0_0_0_1px_#E5E7EB,_0px_4px_12px_0px_rgba(0,_0,_0,_0.122)] overflow-hidden"
      >
        <Icon data-fanta-id="n_0000000000000000000000000K" className="shrink-0" />
        <p
          data-fanta-id="n_0000000000000000000000000M"
          className="shrink-0 self-stretch h-fit font-['Inter'] text-[18px] font-bold leading-[1.5] text-theme-ink"
        >
          Card title
        </p>
        <p
          data-fanta-id="n_0000000000000000000000000N"
          className="shrink-0 self-stretch h-fit font-['Inter'] text-[14px] font-normal leading-[1.5] text-[#4B5563]"
        >
          Limited offer
        </p>
        <Button data-fanta-id="n_0000000000000000000000000P" label="Open" className="shrink-0" />
      </div>
      <Button
        data-fanta-id="n_00000000000000000000000018"
        size="Large"
        label="Get started"
        className="shrink-0"
        onClick={() => navigate("/about")}
      />
      <p
        data-fanta-id="n_00000000000000000000000019"
        className="shrink-0 self-stretch h-fit opacity-theme-muted font-['Inter'] text-[12px] font-normal leading-[1.5] text-[#9CA3AF]"
      >
        Terms apply.
      </p>
      <Icon
        data-fanta-id="n_0000000000000000000000001A"
        className="shrink-0 w-[16px] h-[16px]"
        onClick={() => navigate("/about")}
      />
      <Badge
        data-fanta-id="n_0000000000000000000000001B"
        kind="Warning"
        className="absolute right-[24px] top-[24px]"
      />
    </div>
  );
}
