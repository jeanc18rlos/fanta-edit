import { navigate } from "../../app/routes";
import { Button } from "../../components/atoms/Button";
import heroImage from "../../assets/hero.png";

export function About() {
  return (
    <div
      data-fanta-id="n_00000000000000000000000004"
      className="theme--dark relative w-[390px] h-[844px] bg-theme-surface overflow-hidden"
    >
      <p
        data-fanta-id="n_0000000000000000000000001C"
        className="absolute left-1/2 -translate-x-1/2 top-[40px] w-[200px] h-[36px] font-['Inter'] text-[24px] font-bold leading-[1.5] text-theme-ink"
      >
        About Fanta
      </p>
      <Button
        data-fanta-id="n_0000000000000000000000001D"
        label="Back"
        className="absolute left-[24px] top-[120px]"
        onClick={() => navigate("/")}
      />
      <img
        data-fanta-id="n_0000000000000000000000001E"
        src={heroImage}
        alt="Hero"
        className="absolute left-[24px] right-[24px] top-[200px] w-[342px] h-[200px] object-cover max-w-none"
      />
      <div
        data-fanta-id="n_0000000000000000000000001F"
        className="absolute left-[24px] bottom-[304px] w-[342px] h-[120px] [background-image:linear-gradient(90deg,_#2563EB_0%,_#9333EA_100%)] rounded-tl-[16px] rounded-tr-[16px]"
      />
    </div>
  );
}
