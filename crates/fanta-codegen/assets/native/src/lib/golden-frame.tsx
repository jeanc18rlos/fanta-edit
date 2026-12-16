import type { Decorator } from "@storybook/react-native-web-vite";
import stories from "../../tests/stories.json";

type StoryFrame = {
  id: string;
  golden: string;
  width: number;
  height: number;
  offset: number[];
};

const frames: StoryFrame[] = stories;

/**
 * Renders a story in the box its golden was drawn in: the golden's size, the
 * node at the golden's offset, and the story's mode classes. Storybook runs
 * in a browser, so the box is plain DOM around the React Native story.
 */
export const goldenFrame: Decorator = (Story, context) => {
  const frame = frames.find((entry) => entry.id === context.id);
  const modes: string[] = context.parameters.fanta?.modes ?? [];
  if (!frame) {
    return <Story />;
  }
  return (
    <div
      data-fanta-frame={frame.id}
      className={modes.join(" ")}
      style={{ position: "relative", width: frame.width, height: frame.height }}
    >
      <div style={{ position: "absolute", left: frame.offset[0], top: frame.offset[1] }}>
        <Story />
      </div>
    </div>
  );
};
